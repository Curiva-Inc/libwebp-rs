//! MSA pixel-processing backends: upsampling_msa (7 line-pair upsamplers = all 11 `WebPUpsamplers` modes),
//! rescaler_msa (`WebPRescalerExportRowExpand`), filters_msa (horizontal / vertical / gradient forward filters),
//! lossless_msa (BGRA->RGBA/BGR/RGB, add green, inverse colour transform) and lossless_enc_msa (subtract green, colour
//! transform).
//!
//! * Without the `mips-oracle` feature: the Rust MSA functions are compared with the scalar Rust port on the inputs
//!   where the two are supposed to agree (each test says which).
//! * With `--features mips-oracle`: every ported function is compared with the ORIGINAL C code (build variant `msa`:
//!   MIPS32 init, then the MSA init overrides), cross-compiled for mipsel and run under qemu-user (CPU P5600). The
//!   handlers are crates/webp-difftest/mips/g_pixel_msa.c and g_lossless_msa.c; the case/param/buffer layouts
//!   documented there are mirrored by the `*_apply` functions below.
#![cfg_attr(not(feature = "mips-oracle"), allow(dead_code))]
mod mips_common;
use mips_common::*;

use webp::dsp::filters as filt_s;
use webp::dsp::filters_msa as filt_m;
use webp::dsp::lossless::{self as ll_s, Multipliers};
use webp::dsp::lossless_enc as lle_s;
use webp::dsp::lossless_enc_msa as lle_m;
use webp::dsp::lossless_msa as ll_m;
use webp::dsp::rescaler as resc_s;
use webp::dsp::rescaler_mips32 as resc_32;
use webp::dsp::rescaler_msa as resc_m;
use webp::dsp::upsampling as up_s;
use webp::dsp::upsampling_msa as up_m;
use webp::utils::rescaler::Rescaler;

fn w32(buf: &[u8]) -> Vec<u32> {
    bytes_to_u32s(buf)
}

// =============================================================================================================
// Fancy upsamplers

type UpFn = fn(&[u8], Option<&[u8]>, &[u8], &[u8], &[u8], &[u8], &mut [u8], Option<&mut [u8]>, usize);

// C WEBP_CSP_MODE value (0..=10) -> (bytes per pixel, MSA fn, scalar fn). `WebPInitUpsamplersMSA` installs these 11
// slots: RGBA, BGRA, rgbA, bgrA, RGB, BGR, ARGB, Argb, RGB_565, RGBA_4444, rgbA_4444 (the premultiplied modes use the
// same functions as their straight twins).
fn up_entry(mode: i32) -> (usize, UpFn, UpFn) {
    match mode {
        0 => (3, up_m::upsample_rgb_line_pair, up_s::upsample_rgb_line_pair_c),
        1 | 7 => (4, up_m::upsample_rgba_line_pair, up_s::upsample_rgba_line_pair_c),
        2 => (3, up_m::upsample_bgr_line_pair, up_s::upsample_bgr_line_pair_c),
        3 | 8 => (4, up_m::upsample_bgra_line_pair, up_s::upsample_bgra_line_pair_c),
        4 | 9 => (4, up_m::upsample_argb_line_pair, up_s::upsample_argb_line_pair_c),
        5 | 10 => (2, up_m::upsample_rgba4444_line_pair, up_s::upsample_rgba4444_line_pair_c),
        _ => (2, up_m::upsample_rgb565_line_pair, up_s::upsample_rgb565_line_pair_c),
    }
}

// params [mode, len, has_bottom]; buf: top_y | bottom_y | top_u | top_v | cur_u | cur_v | top_dst (4 len + 8) |
// bottom_dst (4 len + 8). `len` covers 1..=40 and, in one case of six, 33..=140 (the 16-sample vector loop of the C
// runs for len >= 33; the tails for every length mod 32).
fn up_case(rng: &mut Rng, name: &str) -> Case {
    let mode = rng.below(11) as i32;
    let len = if rng.below(6) == 0 { 33 + rng.below(108) as usize } else { 1 + rng.below(40) as usize };
    let h = len.div_ceil(2);
    let buf = rng.bytes(2 * len + 4 * h + 2 * (4 * len + 8));
    Case::new(name, &[mode, len as i32, rng.below(2) as i32], buf)
}

fn up_apply(c: &Case, msa: bool) -> Vec<u8> {
    let (mode, len, has_bottom) = (c.params[0], c.params[1] as usize, c.params[2] != 0);
    let h = len.div_ceil(2);
    let e = up_entry(mode);
    let f = if msa { e.1 } else { e.2 };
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

#[test]
fn upsamplers_vs_scalar() {
    // All seven MSA line-pair upsamplers (11 modes) agree with the scalar C port on every input.
    let mut rng = Rng(0x05a0_0001_2345_6789);
    let mut n = 0;
    for _ in 0..12000 {
        let c = up_case(&mut rng, "msa/UpsampleLinePair");
        assert_eq!(up_apply(&c, true), up_apply(&c, false), "{:?}", c.params);
        n += 1;
    }
    println!("{n} MSA-vs-scalar upsampler cases matched (0 mismatches)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_upsamplers() {
    let mut rng = Rng(0x05a0_1001_2345_6789);
    let cases: Vec<Case> = (0..20000).map(|_| up_case(&mut rng, "msa/UpsampleLinePair")).collect();
    let n = compare_with_c(&cases, |c| up_apply(c, true));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: Upsample{{Rgba,Bgra,Rgb,Bgr,Argb,Rgba4444,Rgb565}}LinePair_MSA (all 11 modes)");
}

// =============================================================================================================
// Rescaler (WebPRescalerExportRowExpand)

fn blank_rescaler() -> Rescaler {
    Rescaler::new(1, 1, 0, 1, 1, 1, 1).expect("blank rescaler")
}

// params [dst_width, num_channels, y_accum, y_sub, fy_scale]; buf: frow | irow | dst bytes (n + 8, noise).
// `in_contract`: frow/irow bounded so that every output is <= 255 (frow, irow <= 255 * x_add, fy_scale = 2^32 / x_add);
// otherwise any 32-bit state (the vector part then stores the low 8 bits of the fixed-point result, the scalar tail
// clips to 255). `dst_width * num_channels` covers every length class of the C: 0..3 (scalar only), 4, 8, 12, 16 + tails.
fn export_case(rng: &mut Rng, name: &str, in_contract: bool) -> Case {
    let n = match rng.below(4) {
        0 => 1 + rng.below(20) as usize,
        1 => 21 + rng.below(40) as usize,
        _ => 1 + rng.below(100) as usize,
    };
    let nch = [1, 1, 2, 3, 4][rng.below(5) as usize] as usize;
    let dw = n.div_ceil(nch).max(1);
    let n = dw * nch;
    let y_sub = 1 + rng.below(2000) as i32;
    let y_accum = if rng.below(3) == 0 { 0 } else { -rng.range(0, y_sub - 1) };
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
        ((0..n).map(|_| rng.word()).collect(), (0..n).map(|_| rng.word()).collect(), rng.word())
    };
    let mut buf = u32s_to_bytes(&frow);
    buf.extend(u32s_to_bytes(&irow));
    buf.extend(rng.bytes(n + 8));
    Case::new(name, &[dw as i32, nch as i32, y_accum, y_sub, fy as i32], buf)
}

fn export_apply(c: &Case, f: fn(&mut Rescaler, &mut [u8])) -> Vec<u8> {
    let p = &c.params;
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

#[test]
fn rescaler_export_vs_scalar() {
    // In-contract (every output fits in 8 bits) the MSA export agrees with the scalar C. Out of contract (any 32-bit
    // state) the vector part stores the low 8 bits where the scalar clips to 255, so they legitimately differ.
    let mut rng = Rng(0x05a0_0002_2345_6789);
    let mut n = 0;
    for _ in 0..8000 {
        let c = export_case(&mut rng, "x", true);
        assert_eq!(
            export_apply(&c, resc_m::webp_rescaler_export_row_expand),
            export_apply(&c, resc_s::webp_rescaler_export_row_expand_c),
            "{:?}",
            c.params
        );
        n += 1;
    }
    println!("{n} MSA-vs-scalar cases matched (rescaler ExportRowExpand, in-contract state)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_export() {
    let mut rng = Rng(0x05a0_1002_2345_6789);
    let cases: Vec<Case> = (0..16000).map(|i| export_case(&mut rng, "msa/ExportRowExpand", i % 2 == 0)).collect();
    let n = compare_with_c(&cases, |c| export_apply(c, resc_m::webp_rescaler_export_row_expand));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: ExportRowExpand_MSA (half in-contract, half full-range 32-bit state)");
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Backend {
    Scalar,
    // The `WebPRescalerDspInit` slots of the original msa build: ImportRow* from MIPS32, ExportRowExpand from MSA,
    // ExportRowShrink the scalar C.
    Msa,
}

fn import_row(r: &mut Rescaler, src: &[u8], b: Backend) {
    match (r.x_expand, b) {
        (false, Backend::Scalar) => resc_s::webp_rescaler_import_row_shrink_c(r, src),
        (true, Backend::Scalar) => resc_s::webp_rescaler_import_row_expand_c(r, src),
        (false, Backend::Msa) => resc_32::webp_rescaler_import_row_shrink(r, src),
        (true, Backend::Msa) => resc_32::webp_rescaler_import_row_expand(r, src),
    }
}

// C: WebPRescalerExportRow (src/dsp/rescaler.c:181) with the backend's slots. Only the 32-bit accumulator.
fn export_row(r: &mut Rescaler, dst: &mut [u8], b: Backend) {
    assert!(!r.use_64bit);
    if r.y_accum <= 0 {
        if r.y_expand {
            match b {
                Backend::Scalar => resc_s::webp_rescaler_export_row_expand_c(r, dst),
                Backend::Msa => resc_m::webp_rescaler_export_row_expand(r, dst),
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
// `one_channel_shrink`: force num_channels = 1 when the x direction shrinks (the original MIPS32 ImportRowShrink as
// compiled by clang mishandles num_channels > 1; that function is not part of this port, see mips_pixel.rs).
fn pipeline_case(rng: &mut Rng, name: &str, one_channel_shrink: bool) -> Case {
    const SIZES: [i32; 14] = [1, 2, 3, 4, 5, 8, 13, 17, 33, 64, 100, 129, 200, 257];
    let pick = |rng: &mut Rng| SIZES[rng.below(SIZES.len() as u32) as usize];
    let (sw, sh, dw, dh) = (pick(rng), pick(rng), pick(rng), pick(rng));
    let nch = if one_channel_shrink && sw >= dw { 1 } else { 1 + rng.below(4) as i32 };
    let dst_stride = dw * nch + rng.below(4) as i32;
    let src_stride = sw * nch + rng.below(4) as i32;
    let mut buf = rng.bytes((src_stride * sh + 8) as usize);
    buf.extend(rng.bytes((dst_stride * dh + 8) as usize));
    Case::new(name, &[sw, sh, dw, dh, nch, dst_stride, src_stride], buf)
}

fn pipeline_apply(c: &Case, b: Backend) -> Vec<u8> {
    let p = &c.params;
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
        let n = pipeline_import(&mut r, sh - y, &src[(y * src_stride) as usize..], src_stride as usize, b);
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
fn rescaler_pipeline_vs_scalar() {
    // Whole WebPRescaler pipeline (import, export, with the MSA ExportRowExpand) against the scalar pipeline. The
    // pixel data is random bytes and the state comes from WebPRescalerInit, i.e. in contract: every export output is
    // <= 255, so the low-8-bit store of the vector part equals the scalar clip.
    let mut rng = Rng(0x05a0_0003_2345_6789);
    let mut n = 0;
    for _ in 0..3000 {
        let c = pipeline_case(&mut rng, "x", false);
        assert_eq!(pipeline_apply(&c, Backend::Msa), pipeline_apply(&c, Backend::Scalar), "{:?}", c.params);
        n += 1;
    }
    println!("{n} MSA-vs-scalar whole-rescaler cases matched (0 mismatches)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_pipeline() {
    // unmodified C: 1 channel when the x direction shrinks (see `pipeline_case`)
    let mut rng = Rng(0x05a0_1003_2345_6789);
    let cases: Vec<Case> = (0..6000).map(|_| pipeline_case(&mut rng, "msa/RescalerPipeline", true)).collect();
    let n = compare_with_c(&cases, |c| pipeline_apply(c, Backend::Msa));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: whole WebPRescaler pipeline, msa build (ExportRowExpand_MSA)");
}

// =============================================================================================================
// Filters

type FilterFn = fn(&[u8], usize, usize, usize, &mut [u8]);

// which: 1 horizontal, 2 vertical, 3 gradient (WEBP_FILTER_TYPE)
fn filter_fn(which: i32, msa: bool) -> FilterFn {
    match (which, msa) {
        (1, true) => filt_m::horizontal_filter,
        (2, true) => filt_m::vertical_filter,
        (3, true) => filt_m::gradient_filter,
        (1, false) => filt_s::horizontal_filter_c,
        (2, false) => filt_s::vertical_filter_c,
        _ => filt_s::gradient_filter_c,
    }
}

// params [which, width, height, stride]; buf: in (stride * height) | out (stride * height, pre-filled with noise).
// width 1..=140 (the C vector loops run for width - 1 >= 16 and >= 32, with every tail length).
fn filter_case(rng: &mut Rng, name: &str) -> Case {
    let which = 1 + rng.below(3) as i32;
    let width = if rng.below(3) == 0 { 1 + rng.below(140) as usize } else { 1 + rng.below(40) as usize };
    let height = 1 + rng.below(5) as usize;
    let stride = width + rng.below(4) as usize;
    let mut buf = if rng.below(4) == 0 {
        // smooth-ish data: small steps, so the gradient predictor rarely saturates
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
    Case::new(name, &[which, width as i32, height as i32, stride as i32], buf)
}

fn filter_apply(c: &Case, msa: bool) -> Vec<u8> {
    let p = &c.params;
    let (which, w, h, stride) = (p[0], p[1] as usize, p[2] as usize, p[3] as usize);
    let n = stride * h;
    let mut buf = c.buf.clone();
    let (inp, out) = buf.split_at_mut(n);
    filter_fn(which, msa)(inp, w, h, stride, out);
    buf
}

#[test]
fn filters_vs_scalar() {
    // All three MSA forward filters agree with the scalar C on every input.
    let mut rng = Rng(0x05a0_0004_2345_6789);
    let mut n = 0;
    for _ in 0..8000 {
        let c = filter_case(&mut rng, "msa/Filter");
        assert_eq!(filter_apply(&c, true), filter_apply(&c, false), "{:?}", c.params);
        n += 1;
    }
    println!("{n} MSA-vs-scalar filter cases matched (0 mismatches)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_filters() {
    let mut rng = Rng(0x05a0_1004_2345_6789);
    let cases: Vec<Case> = (0..16000).map(|_| filter_case(&mut rng, "msa/Filter")).collect();
    let n = compare_with_c(&cases, |c| filter_apply(c, true));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: Horizontal/Vertical/GradientFilter_MSA");
}

// =============================================================================================================
// Lossless decoder (lossless_msa.c) and encoder (lossless_enc_msa.c) functions. Every buffer ends with 16 guard bytes
// (see g_lossless_msa.c); the MSA tail code of TransformColor(Inverse) reads (never writes) up to 12 bytes past the
// last pixel, so for the Rust port those words are zero and the test checks that the guard stays untouched.

const GUARD: usize = 16;

fn mult(p: &[i32]) -> Multipliers {
    Multipliers { green_to_red: p[0] as u8, green_to_blue: p[1] as u8, red_to_blue: p[2] as u8 }
}
/// A multiplier byte biased toward the int8 limits.
fn mbyte(rng: &mut Rng) -> i32 {
    match rng.below(8) {
        0 => 0,
        1 => 127,
        2 => 128,
        3 => 255,
        4 => 1,
        _ => rng.below(256) as i32,
    }
}
/// A pixel count: mostly 0..=41 (every remainder class of the 16/12/8/4/1 block structure), now and then 100..=300.
fn pixel_count(rng: &mut Rng, i: usize) -> usize {
    if i.is_multiple_of(25) {
        100 + rng.below(200) as usize
    } else {
        rng.below(42) as usize
    }
}
fn with_guard(mut b: Vec<u8>, rng: &mut Rng) -> Vec<u8> {
    b.extend(rng.bytes(GUARD));
    b
}

// add_green: params [n]; buf: u32 src[n] | u32 dst[n] | guard
fn gen_add_green(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = pixel_count(rng, i);
            let b = with_guard(u32s_to_bytes(&rng.words(2 * n)), rng);
            Case::new(&format!("{variant}/add_green"), &[n as i32], b)
        })
        .collect()
}

fn run_add_green(c: &Case, msa: bool) -> Vec<u8> {
    let n = c.params[0] as usize;
    let w = w32(&c.buf[..8 * n]);
    let mut dst = w[n..].to_vec();
    if msa {
        ll_m::vp8l_add_green_to_blue_and_red(&w[..n], n, &mut dst);
    } else {
        ll_s::vp8l_add_green_to_blue_and_red_c(&w[..n], n, &mut dst);
    }
    let mut out = c.buf[..4 * n].to_vec();
    out.extend(u32s_to_bytes(&dst));
    out.extend_from_slice(&c.buf[8 * n..]);
    out
}

// tci: params [g2r, g2b, r2b, n]; buf: u32 src[n] | u32 dst[n] | guard
fn gen_tci(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = pixel_count(rng, i);
            let p = [mbyte(rng), mbyte(rng), mbyte(rng), n as i32];
            let b = with_guard(u32s_to_bytes(&rng.words(2 * n)), rng);
            Case::new(&format!("{variant}/tci"), &p, b)
        })
        .collect()
}

fn run_tci(c: &Case, msa: bool) -> Vec<u8> {
    let n = c.params[3] as usize;
    let m = mult(&c.params);
    let w = w32(&c.buf[..8 * n]);
    let mut dst = w[n..].to_vec();
    if msa {
        ll_m::vp8l_transform_color_inverse(&m, &w[..n], n, &mut dst);
    } else {
        ll_s::vp8l_transform_color_inverse_c(&m, &w[..n], n, &mut dst);
    }
    let mut out = c.buf[..4 * n].to_vec();
    out.extend(u32s_to_bytes(&dst));
    out.extend_from_slice(&c.buf[8 * n..]);
    out
}

// bgra_to_*: params [n, off]; buf: u32 src[n] | dst bytes (`off` bytes after the src array: n * bpp + 4 guard bytes)
type ConvFn = fn(&[u32], usize, &mut [u8]);
const CONVERSIONS: [(&str, usize, ConvFn, ConvFn); 3] = [
    ("bgra_to_rgb", 3, ll_m::vp8l_convert_bgra_to_rgb, ll_s::vp8l_convert_bgra_to_rgb_c),
    ("bgra_to_rgba", 4, ll_m::vp8l_convert_bgra_to_rgba, ll_s::vp8l_convert_bgra_to_rgba_c),
    ("bgra_to_bgr", 3, ll_m::vp8l_convert_bgra_to_bgr, ll_s::vp8l_convert_bgra_to_bgr_c),
];

fn gen_conv(rng: &mut Rng, variant: &str, name: &str, bpp: usize, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = pixel_count(rng, i);
            let off = rng.below(4) as usize; // dst alignment (the C stores with unaligned vector/word stores)
            let mut buf = u32s_to_bytes(&rng.words(n));
            buf.extend(rng.bytes(off + n * bpp + 4)); // dst area + a 4-byte guard the function must not touch
            Case::new(&format!("{variant}/{name}"), &[n as i32, off as i32], buf)
        })
        .collect()
}

fn run_conv(c: &Case, bpp: usize, f: ConvFn) -> Vec<u8> {
    let (n, off) = (c.params[0] as usize, c.params[1] as usize);
    let src = w32(&c.buf[..4 * n]);
    let mut out = c.buf.clone();
    f(&src, n, &mut out[4 * n + off..4 * n + off + n * bpp]);
    out
}

// subtract_green: params [n]; buf: u32 data[n] | guard (in place)
fn gen_subtract_green(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = pixel_count(rng, i);
            let b = with_guard(u32s_to_bytes(&rng.words(n)), rng);
            Case::new(&format!("{variant}/subtract_green"), &[n as i32], b)
        })
        .collect()
}

fn run_subtract_green(c: &Case, msa: bool) -> Vec<u8> {
    let n = c.params[0] as usize;
    let mut w = w32(&c.buf[..4 * n]);
    if msa {
        lle_m::vp8l_subtract_green_from_blue_and_red(&mut w, n);
    } else {
        lle_s::vp8l_subtract_green_from_blue_and_red_c(&mut w, n);
    }
    let mut out = u32s_to_bytes(&w);
    out.extend_from_slice(&c.buf[4 * n..]);
    out
}

// transform_color: params [g2r, g2b, r2b, n]; buf: u32 data[n] | guard (in place)
fn gen_transform_color(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = pixel_count(rng, i);
            let p = [mbyte(rng), mbyte(rng), mbyte(rng), n as i32];
            let b = with_guard(u32s_to_bytes(&rng.words(n)), rng);
            Case::new(&format!("{variant}/transform_color"), &p, b)
        })
        .collect()
}

fn run_transform_color(c: &Case, msa: bool) -> Vec<u8> {
    let n = c.params[3] as usize;
    let m = mult(&c.params);
    let mut w = w32(&c.buf[..4 * n]);
    if msa {
        lle_m::vp8l_transform_color(&m, &mut w, n);
    } else {
        lle_s::vp8l_transform_color_c(&m, &mut w, n);
    }
    let mut out = u32s_to_bytes(&w);
    out.extend_from_slice(&c.buf[4 * n..]);
    out
}

fn assert_same(cases: &[Case], what: &str, f: impl Fn(&Case, bool) -> Vec<u8>) -> usize {
    for (i, c) in cases.iter().enumerate() {
        assert_eq!(f(c, true), f(c, false), "{what}: MSA Rust != scalar Rust on case #{i} {} {:?}", c.name, c.params);
    }
    println!("{what}: {} MSA-vs-scalar cases matched (0 mismatches)", cases.len());
    cases.len()
}

#[test]
fn lossless_msa_matches_scalar() {
    // Every MSA lossless function agrees with the scalar C port on every input (all 32-bit pixel values, all
    // multiplier bytes).
    let mut rng = Rng(0x05a0_0005_2345_6789);
    let mut total = 0;
    total += assert_same(&gen_add_green(&mut rng, "msa", 6000), "add_green_to_blue_and_red", run_add_green);
    total += assert_same(&gen_tci(&mut rng, "msa", 8000), "transform_color_inverse", run_tci);
    for &(name, bpp, msa, scalar) in &CONVERSIONS {
        let cases = gen_conv(&mut rng, "msa", name, bpp, 6000);
        for (i, c) in cases.iter().enumerate() {
            assert_eq!(run_conv(c, bpp, msa), run_conv(c, bpp, scalar), "{name}: case #{i} {:?}", c.params);
        }
        println!("{name}: {} MSA-vs-scalar cases matched (0 mismatches)", cases.len());
        total += cases.len();
    }
    total += assert_same(&gen_subtract_green(&mut rng, "msa", 6000), "subtract_green_from_blue_and_red", run_subtract_green);
    total += assert_same(&gen_transform_color(&mut rng, "msa", 8000), "transform_color", run_transform_color);
    println!("lossless (MSA): {total} cases matched the scalar port");
}

#[cfg(feature = "mips-oracle")]
mod oracle {
    use super::*;

    fn report(what: &str, n: usize) {
        println!("{what}: {n} differential cases matched (0 mismatches) vs C under qemu");
    }

    #[test]
    fn msa_lossless_decoder_matches_c() {
        let mut rng = Rng(0x05a0_1005_2345_6789);
        let cases = gen_add_green(&mut rng, "msa", 10000);
        report("AddGreenToBlueAndRed_MSA", compare_with_c(&cases, |c| run_add_green(c, true)));
        let cases = gen_tci(&mut rng, "msa", 14000);
        report("TransformColorInverse_MSA", compare_with_c(&cases, |c| run_tci(c, true)));
        for &(name, bpp, msa, _) in &CONVERSIONS {
            let cases = gen_conv(&mut rng, "msa", name, bpp, 10000);
            let what = match name {
                "bgra_to_rgb" => "ConvertBGRAToRGB_MSA",
                "bgra_to_rgba" => "ConvertBGRAToRGBA_MSA",
                _ => "ConvertBGRAToBGR_MSA",
            };
            report(what, compare_with_c(&cases, |c| run_conv(c, bpp, msa)));
        }
    }

    #[test]
    fn msa_lossless_encoder_matches_c() {
        let mut rng = Rng(0x05a0_1006_2345_6789);
        let cases = gen_subtract_green(&mut rng, "msa", 10000);
        report("SubtractGreenFromBlueAndRed_MSA", compare_with_c(&cases, |c| run_subtract_green(c, true)));
        let cases = gen_transform_color(&mut rng, "msa", 14000);
        report("TransformColor_MSA", compare_with_c(&cases, |c| run_transform_color(c, true)));
    }

    /// Symbol names of the functions the oracle's dispatch pointers point to (`nm` on the cross-built runner).
    fn pointer_names(name: &str, n: usize) -> Vec<String> {
        build_oracle("msa");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let runner = root.join("third_party/mips-oracle/msa/runner");
        let out = std::process::Command::new("nm").arg(&runner).output().expect("nm");
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let case = Case::new(&format!("msa/{name}"), &[], vec![0u8; 4 * n]);
        let lines = run_oracle_lines("msa", std::slice::from_ref(&case), true);
        let bytes: Vec<u8> = (0..4 * n).map(|i| u8::from_str_radix(&lines[0][2 * i..2 * i + 2], 16).unwrap()).collect();
        bytes_to_u32s(&bytes)
            .iter()
            .map(|&addr| {
                let want = format!("{addr:08x}");
                let names: Vec<&str> =
                    text.lines().filter(|l| l.starts_with(&want)).filter_map(|l| l.split_whitespace().nth(2)).collect();
                assert!(!names.is_empty(), "no symbol at {want}");
                names.join("|")
            })
            .collect()
    }

    #[test]
    fn oracle_dispatch_points_at_the_msa_code() {
        // Lossless: exactly the five decoder and two encoder slots that the MSA inits install are *_MSA; the others
        // are not (so the differential tests above exercise the MSA code and nothing else for these slots).
        let l = pointer_names("pointers_lossless", 12);
        let want_msa = [
            "ConvertBGRAToRGBA_MSA",
            "ConvertBGRAToBGR_MSA",
            "ConvertBGRAToRGB_MSA",
            "AddGreenToBlueAndRed_MSA",
            "TransformColorInverse_MSA",
            "SubtractGreenFromBlueAndRed_MSA",
            "TransformColor_MSA",
        ];
        assert_eq!(l[..7], want_msa.map(String::from));
        assert!(l[7..].iter().all(|n| !n.contains("_MSA")), "MSA overrides a slot it should not: {:?}", &l[7..]);

        // Pixel: 11 upsampler slots, ExportRowExpand (a function named ...MIPSdspR2 in the MSA source), nothing else.
        let p = pointer_names("pointers_pixel", 11 + 4 + 3 + 3 + 11 + 11);
        let want_up = [
            "UpsampleRgbLinePair",      // MODE_RGB
            "UpsampleRgbaLinePair",     // MODE_RGBA
            "UpsampleBgrLinePair",      // MODE_BGR
            "UpsampleBgraLinePair",     // MODE_BGRA
            "UpsampleArgbLinePair",     // MODE_ARGB
            "UpsampleRgba4444LinePair", // MODE_RGBA_4444
            "UpsampleRgb565LinePair",   // MODE_RGB_565
            "UpsampleRgbaLinePair",     // MODE_rgbA
            "UpsampleBgraLinePair",     // MODE_bgrA
            "UpsampleArgbLinePair",     // MODE_Argb
            "UpsampleRgba4444LinePair", // MODE_rgbA_4444
        ];
        assert_eq!(p[..11], want_up.map(String::from));
        // ExportRowExpand: the MSA file installs a function that is (still) named MIPSdspR2; the DSP R2 file of
        // the same name is not compiled in this build (variant msa: no -mdspr2), so the symbol is the MSA one.
        assert_eq!(p[11], "RescalerExportRowExpand_MIPSdspR2");
        assert_ne!(p[12], "RescalerExportRowShrink_MIPSdspR2", "ExportRowShrink must stay the scalar C");
        // Import functions stay MIPS32; filters are the MSA ones; unfilters are not touched by MSA.
        assert_eq!(p[13], "ImportRowExpand_MIPS32");
        assert_eq!(p[14], "ImportRowShrink_MIPS32");
        assert_eq!(p[15..18], ["HorizontalFilter_MSA", "VerticalFilter_MSA", "GradientFilter_MSA"].map(String::from));
        assert!(p[18..21].iter().all(|n| !n.contains("_MSA")), "unfilters: {:?}", &p[18..21]);
        // YUV444 converters and samplers: not touched by MSA.
        assert!(p[21..].iter().all(|n| !n.contains("_MSA")), "{:?}", &p[21..]);
        println!("oracle dispatch pointers: 12 lossless + 43 pixel slots checked against the symbol table");
    }
}
