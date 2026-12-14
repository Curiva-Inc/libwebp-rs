//! The harnesses. Each `fuzz_one(data)` has the logic of the upstream harness of the same name
//! (`oracle/libwebp/tests/fuzzer/*.cc`, `oracle/libwebp/fuzzer/sharpyuv_fuzzer.cc`) and the libFuzzer entry
//! shape. Where upstream's harness receives structured arguments from fuzztest domains (decoder options,
//! colourspaces, encoder configurations, pictures, ...), they are derived here from the input bytes
//! ([`Params`] for byte-string inputs, [`Reader`] for structured inputs), with the same value ranges.
//!
//! Differences from upstream, all deliberate:
//! * the C library is run on the same input and the two outputs are compared ([`diff`]);
//! * "optimization levels" (`SetOptimization`) become the port's SIMD-on / SIMD-off legs;
//! * the animation canvas guard is 16 Mpixel instead of upstream's 2.5 GB RSS bound;
//! * negative-stride pictures (`PictureHasTransparencyValidTest`) are not representable in the port's owned
//!   planes and are not run.
use crate::obs::*;
use crate::{cref, ops_dec, ops_enc, ops_mux};
use std::sync::atomic::{AtomicBool, Ordering};
use webp::dec::buffer::*;
use webp::dec::webp::*;
use webp::demux::demux::*;
use webp::dsp::cpu::{set_cpu_override, with_simd_disabled, with_simd_forced};
use webp::types::VP8StatusCode;
use webp::utils::rescaler::webp_rescaler_get_scaled_dimensions;

static SIMD_PRIMARY: AtomicBool = AtomicBool::new(false);

/// `true`: the port runs with its SIMD paths (compare against a C built with `--features simd`); `false`
/// (default): the port runs scalar and is compared against the scalar C. Process-global.
pub fn set_simd(on: bool) {
    SIMD_PRIMARY.store(on, Ordering::Relaxed);
    set_cpu_override(if on { None } else { Some(false) });
}

/// Runs `f` on the leg that is not the primary one (SIMD when the primary leg is scalar and vice versa).
pub fn other_leg<R>(f: impl FnOnce() -> R) -> R {
    if SIMD_PRIMARY.load(Ordering::Relaxed) {
        with_simd_disabled(f)
    } else {
        with_simd_forced(f)
    }
}

/// Runs port-only code (no C counterpart) so that a panic becomes a `PortPanic` finding.
pub fn solo<F: FnOnce()>(harness: &'static str, op: &'static str, f: F) {
    install_panic_hook();
    if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        if e.downcast_ref::<Finding>().is_some() {
            std::panic::resume_unwind(e);
        }
        let msg = if let Some(s) = e.downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = e.downcast_ref::<String>() {
            s.clone()
        } else {
            String::new()
        };
        find(Kind::PortPanic, harness, format!("op {op}: {msg}"));
    }
}

// ---------------------------------------------------------------------------------------------------------
// Shared pieces

/// `IsImageTooBig` for WebP input.
pub fn too_big(d: &[u8]) -> bool {
    if let Some((w, h)) = webp_get_info(d) {
        if w <= 0 || h <= 0 {
            return false;
        }
        let cw = (w as u64).div_ceil(8) * 8;
        let ch = (h as u64).div_ceil(8) * 8;
        return cw > FUZZ_PX_LIMIT || ch > FUZZ_PX_LIMIT || cw * ch > FUZZ_PX_LIMIT;
    }
    false
}

/// `ArbitraryValidWebPDecoderOptions`.
pub fn valid_options(p: &mut Params) -> [i32; 14] {
    [
        p.range(0, 1),
        p.range(0, 1),
        p.range(0, 1),
        p.range(0, 10),
        p.range(0, 10),
        p.range(1, 10),
        p.range(1, 10),
        p.range(0, 1),
        p.range(1, 10),
        p.range(1, 10),
        p.range(0, 1),
        p.range(0, 100),
        p.range(0, 1),
        p.range(0, 100),
    ]
}

/// `ArbitraryWebPDecoderOptions` (arbitrary ints; booleans and sizes biased so that valid cases are common).
pub fn arbitrary_options(p: &mut Params) -> [i32; 14] {
    let mut o = [0i32; 14];
    for v in o.iter_mut() {
        *v = match p.next() % 4 {
            0 => p.i32(),
            1 => p.range(-2, 12),
            2 => p.range(0, 1),
            _ => p.range(0, 100),
        };
    }
    o
}

fn cmp_features(h: &'static str, d: &[u8]) {
    diff(h, "features", || cref::features(d), || ops_dec::features(d));
}

/// The decoded size after cropping/scaling is bounded as upstream's advanced_api harness does.
fn scaling_too_big(w: i32, h: i32, o: &[i32; 14]) -> bool {
    if o[7] == 0 {
        return false;
    }
    let (mut iw, mut ih) = (w, h);
    if o[2] != 0 {
        let (cw, ch) = (o[5], o[6]);
        let (x, y) = (o[3] & !1, o[4] & !1);
        if webp_check_crop_dimensions(w, h, x, y, cw, ch) {
            iw = cw;
            ih = ch;
        }
    }
    if let Some((sw, sh)) = webp_rescaler_get_scaled_dimensions(iw, ih, o[8], o[9]) {
        let mut lim = FUZZ_PX_LIMIT;
        if sw != w || sh != h {
            lim /= 2;
        }
        let ops = (sw.max(w) as u64) * (sh.max(h) as u64);
        return ops > lim;
    }
    false
}

// ---------------------------------------------------------------------------------------------------------
// dec_fuzzer

pub mod dec {
    use super::*;
    pub fn fuzz_one(data: &[u8]) {
        if too_big(data) {
            return;
        }
        cmp_features("dec", data);
        for variant in 0..2u64 {
            let mut p = Params::from_data(data, variant);
            let opts = valid_options(&mut p);
            // upstream decodes into the default colourspace (RGB); the second variant tries any of them
            let csp = if variant == 0 { MODE_RGB } else { p.range(0, MODE_LAST - 1) };
            diff("dec", "decode", || cref::decode(data, &opts, csp), || ops_dec::decode(data, &opts, csp));
            // Lossless decoding must not depend on the SIMD level (upstream: CompareDecodeOptimizations).
            let (o1, r1) = ops_dec::decode_full(data, &opts, csp);
            if let Some((VP8StatusCode::Ok, buf)) = &r1 {
                let mut f = WebPBitstreamFeatures::default();
                webp_get_features(data, &mut f);
                if f.format == 2 {
                    let (o2, _) = other_leg(|| ops_dec::decode_full(data, &opts, csp));
                    let _ = buf;
                    check("dec", "lossless decode differs between SIMD levels", o1.v == o2.v);
                }
            }
            if let Some((s, _)) = &r1 {
                check("dec", "WebPDecode returned SUSPENDED/USER_ABORT", !matches!(s, VP8StatusCode::Suspended | VP8StatusCode::UserAbort));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// simple_api_fuzzer

pub mod simple_api {
    use super::*;
    pub fn fuzz_one(data: &[u8]) {
        cmp_features("simple_api", data);
        let Some((w, h)) = webp_get_info(data) else { return };
        if (w as u64) * (h as u64) > FUZZ_PX_LIMIT {
            return;
        }
        let value = fuzz_hash(data);
        diff("simple_api", "simple", || cref::simple(data, value), || ops_dec::simple(data, value));
        // exercise a few other dispatch values too, so that every entry point sees every input
        let mut p = Params::from_data(data, 9);
        let v2 = p.u8();
        diff("simple_api", "simple2", || cref::simple(data, v2), || ops_dec::simple(data, v2));
    }
}

// ---------------------------------------------------------------------------------------------------------
// advanced_api_fuzzer (+ the two rescaler tests)

pub mod advanced_api {
    use super::*;

    pub fn fuzz_one(data: &[u8]) {
        decode_test(data);
        let mut p = Params::from_data(data, 77);
        rescaler_dims_test(&mut p);
        if p.next().is_multiple_of(4) {
            rescaler_test(&mut p);
        }
    }

    fn decode_test(data: &[u8]) {
        let mut f = WebPBitstreamFeatures::default();
        cmp_features("advanced_api", data);
        if webp_get_features(data, &mut f) != VP8StatusCode::Ok {
            return;
        }
        if (f.width as u64) * (f.height as u64) > FUZZ_PX_LIMIT {
            return;
        }
        let mut p = Params::from_data(data, 3);
        let factor_u8 = p.u8();
        let csp = p.range(0, MODE_LAST - 1);
        let incremental = p.bool();
        let dopts = valid_options(&mut p);
        let value = fuzz_hash(data);
        let factor = factor_u8 as f32 / 255.0;
        let mut o = dopts;
        if o[2] != 0 {
            o[5] = 1.max((f.width as f32 * (1.0 - factor)) as i32);
            o[6] = 1.max((f.height as f32 * (1.0 - factor)) as i32);
            o[3] = dopts[3] % (f.width - o[5] + 1);
            o[4] = dopts[4] % (f.height - o[6] + 1);
        }
        if o[7] != 0 {
            o[8] = (f.width as f32 * factor * 2.0) as i32;
            o[9] = (f.height as f32 * factor * 2.0) as i32;
        }
        for i in 0..2 {
            if i == 1 {
                let off = 50;
                if off + 56 >= data.len() {
                    break;
                }
                for (k, v) in o.iter_mut().enumerate() {
                    *v = i32::from_ne_bytes(data[off + 4 * k..off + 4 * k + 4].try_into().unwrap());
                }
                if scaling_too_big(f.width, f.height, &o) {
                    break;
                }
            }
            if incremental {
                let mode = if data.len() & 8 != 0 { 0 } else { 1 };
                let step0 = value as usize + 1;
                diff("advanced_api", "idec", || cref::idec(data, &o, csp, mode, step0), || ops_dec::idec(data, &o, csp, mode, step0));
                // incremental decoding agrees with one-shot decoding
                let (_, ir) = ops_dec::idec_full(data, &o, csp, mode, step0);
                let (_, dr) = ops_dec::decode_full(data, &o, csp);
                if let (Some((is, ib)), Some((ds, db))) = (ir, dr) {
                    check("advanced_api", "incremental status NOT_ENOUGH_DATA/USER_ABORT", !matches!(is, VP8StatusCode::NotEnoughData | VP8StatusCode::UserAbort));
                    if is != VP8StatusCode::OutOfMemory && ds != VP8StatusCode::OutOfMemory {
                        if ds == VP8StatusCode::Ok {
                            check("advanced_api", "one-shot OK but incremental not OK", is == VP8StatusCode::Ok);
                            if is == VP8StatusCode::Ok {
                                check("advanced_api", "incremental output differs from one-shot", ops_dec::dec_buffers_equal(&ib, &db));
                            }
                        } else if is == VP8StatusCode::Ok {
                            check("advanced_api", "incremental OK but one-shot status is not NOT_ENOUGH_DATA", ds == VP8StatusCode::NotEnoughData);
                        }
                    }
                }
            } else {
                diff("advanced_api", "decode", || cref::decode(data, &o, csp), || ops_dec::decode(data, &o, csp));
                let (_, r) = ops_dec::decode_full(data, &o, csp);
                if let Some((VP8StatusCode::Ok, _)) = r {
                    if o[2] == 0 && webp_is_alpha_mode(csp) {
                        alpha_cross_check(data, &f);
                    }
                }
            }
        }
    }

    /// A lossless ALPH chunk decodes standalone as a VP8L image (upstream's cross-check).
    fn alpha_cross_check(data: &[u8], f: &WebPBitstreamFeatures) {
        let mut hd = WebPHeaderStructure::new(data);
        hd.have_all_data = true;
        if webp_parse_headers(&mut hd) != VP8StatusCode::Ok || hd.is_lossless {
            return;
        }
        let Some(alpha) = hd.alpha_data else { return };
        if alpha.len() <= 1 || (alpha[0] & 3) != 1 {
            return;
        }
        let w = (f.width - 1) as u32;
        let h = (f.height - 1) as u32;
        let bits = w | (h << 14);
        let mut vp8l = vec![0x2fu8];
        vp8l.extend_from_slice(&bits.to_le_bytes());
        vp8l.extend_from_slice(&alpha[1..]);
        let mut c = WebPDecoderConfig::default();
        let s = webp_decode(&vp8l, &mut c);
        check("advanced_api", "standalone VP8L decode of lossless ALPH failed", matches!(s, VP8StatusCode::Ok | VP8StatusCode::OutOfMemory));
    }

    fn arb_dim(p: &mut Params) -> i32 {
        match p.next() % 3 {
            0 => 0,
            1 => p.range(1, 16383),
            _ => p.i32(),
        }
    }

    fn rescaler_dims_test(p: &mut Params) {
        let (sw, sh, iw, ih) = (arb_dim(p), arb_dim(p), arb_dim(p), arb_dim(p));
        diff("advanced_api", "scaled_dims", || cref::scaled_dims(sw, sh, iw, ih), || ops_enc::scaled_dims(sw, sh, iw, ih));
        // upstream's closed-form expectation
        let r = webp_rescaler_get_scaled_dimensions(sw, sh, iw, ih);
        let mut expected = None;
        if sw > 0 && sh > 0 && iw >= 0 && ih >= 0 && (iw > 0 || ih > 0) {
            let (mut ew, mut eh) = (iw as u64, ih as u64);
            if ew == 0 {
                ew = (sw as u64 * eh).div_ceil(sh as u64);
            } else if eh == 0 {
                eh = (sh as u64 * ew).div_ceil(sw as u64);
            }
            let max = (i32::MAX / 2) as u64;
            if ew > 0 && eh > 0 && ew <= max && eh <= max {
                expected = Some((ew as i32, eh as i32));
            }
        }
        check("advanced_api", "WebPRescalerGetScaledDimensions differs from the closed form", r == expected);
    }

    fn rescaler_test(p: &mut Params) {
        let dim = |p: &mut Params| if p.bool() { p.range(1, 64) } else { p.range(1, 16383) };
        let (sw, sh, dw, dh) = (dim(p), dim(p), dim(p), dim(p));
        let nch = if p.bool() { 1 } else { 4 };
        let pat_len = p.range(1, 32) as usize;
        let pattern: Vec<u8> = (0..pat_len).map(|_| p.u8()).collect();
        let dst_bytes = dw as u64 * dh as u64 * nch as u64;
        if dst_bytes > (1 << 18) {
            return;
        }
        let import_ops = sw.max(dw) as u64 * sh as u64 * nch as u64;
        if import_ops + dst_bytes > (4 << 20) {
            return;
        }
        let row: Vec<u8> = (0..sw as usize * nch as usize).map(|i| pattern[i % pattern.len()]).collect();
        let mut lo = [255u8; 4];
        let mut hi = [0u8; 4];
        for x in 0..sw as usize {
            for c in 0..nch as usize {
                let v = row[x * nch as usize + c];
                lo[c] = lo[c].min(v);
                hi[c] = hi[c].max(v);
            }
        }
        diff("advanced_api", "rescale", || cref::rescale(sw, sh, dw, dh, nch, &row), || ops_enc::rescale(sw, sh, dw, dh, nch, &row).0);
        let (o1, dst, zero) = ops_enc::rescale(sw, sh, dw, dh, nch, &row);
        let (o2, _, _) = other_leg(|| ops_enc::rescale(sw, sh, dw, dh, nch, &row));
        check("advanced_api", "rescaler output differs between SIMD levels", o1.v == o2.v);
        if !zero && o1.v.first() == Some(&1) {
            for (i, &v) in dst.iter().enumerate() {
                let c = i % nch as usize;
                let (l, h) = ((lo[c] as i32 - 1).max(0), (hi[c] as i32 + 1).min(255));
                check("advanced_api", "rescaled sample outside [min-1, max+1]", (v as i32) >= l && (v as i32) <= h);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// animation_api_fuzzer / animdecoder_fuzzer

const ANIM_PX_LIMIT: u64 = 16 * 1024 * 1024;

pub mod animation_api {
    use super::*;
    pub fn fuzz_one(data: &[u8]) {
        let Some(dm) = webp_demux(data) else {
            diff("animation_api", "guard", || cref::anim_guard(data, FUZZ_FRAME_LIMIT), || ops_dec::anim_guard(data, FUZZ_FRAME_LIMIT));
            return;
        };
        let cw = webp_demux_get_i(&dm, FormatFeature::CanvasWidth) as u64;
        let ch = webp_demux_get_i(&dm, FormatFeature::CanvasHeight) as u64;
        let mut too_big = cw * ch > FUZZ_PX_LIMIT;
        if !too_big {
            for i in 0..FUZZ_FRAME_LIMIT {
                let mut it = WebPIterator::default();
                if !webp_demux_get_frame(&dm, i + 1, &mut it) {
                    break;
                }
                if let Some((w, h)) = webp_get_info(it.fragment) {
                    if (w as u64) * (h as u64) > FUZZ_PX_LIMIT {
                        too_big = true;
                        break;
                    }
                }
            }
        }
        drop(dm);
        diff("animation_api", "guard", || cref::anim_guard(data, FUZZ_FRAME_LIMIT), || ops_dec::anim_guard(data, FUZZ_FRAME_LIMIT));
        if too_big {
            return;
        }
        let mut p = Params::from_data(data, 5);
        let use_threads = p.bool();
        let csp = [MODE_RGBA, MODE_BGRA, MODE_PREMUL_RGBA, MODE_PREMUL_BGRA][p.range(0, 3) as usize];
        diff("animation_api", "animdec", || cref::animdec(data, use_threads, csp, FUZZ_FRAME_LIMIT), || ops_dec::animdec(data, use_threads, csp, FUZZ_FRAME_LIMIT));
    }
}

pub mod animdecoder {
    use super::*;
    pub fn fuzz_one(data: &[u8]) {
        let mut f = WebPBitstreamFeatures::default();
        if webp_get_features(data, &mut f) == VP8StatusCode::Ok && (f.width as u64) * (f.height as u64) > ANIM_PX_LIMIT {
            return;
        }
        // canvas size from the demuxer (the animation decoder allocates it up front)
        if let Some(dm) = webp_demux(data) {
            let cw = webp_demux_get_i(&dm, FormatFeature::CanvasWidth) as u64;
            let ch = webp_demux_get_i(&dm, FormatFeature::CanvasHeight) as u64;
            if cw * ch > ANIM_PX_LIMIT {
                return;
            }
        }
        diff("animdecoder", "animdec", || cref::animdec(data, false, -1, 24), || ops_dec::animdec(data, false, -1, 24));
    }
}

// ---------------------------------------------------------------------------------------------------------
// mux_demux_api_fuzzer

pub mod mux_demux_api {
    use super::*;
    pub fn fuzz_one(data: &[u8]) {
        let mut p = Params::from_data(data, 11);
        let mut flags = [0i32; 10];
        for f in flags.iter_mut() {
            *f = p.range(0, 2);
        }
        // Mux API
        let copy = data.len() & 2 != 0;
        diff("mux_demux_api", "mux_read", || cref::mux_read(data, copy, &flags, FUZZ_FRAME_LIMIT), || ops_mux::mux_read(data, copy, &flags, FUZZ_FRAME_LIMIT));
        // Demux API (both the complete and the partial parser, plus all iterators)
        for partial in [false, true] {
            diff(
                "mux_demux_api",
                "demux_dump",
                || cref::demux_dump(data, partial).into_iter().map(|x| x as i64 as u64).collect(),
                || {
                    let mut o = Obs::new();
                    for x in ops_mux::demux_dump(data, partial) {
                        o.p("demux", x);
                    }
                    o
                },
            );
        }
        // Mux edit API
        let dim = |p: &mut Params| match p.next() % 3 {
            0 => p.i32(),
            1 => p.range(0, (1 << 16) - 1),
            _ => p.range(0, 1 << 24),
        };
        let ints = [
            dim(&mut p),
            dim(&mut p),
            p.i32(),
            p.i32(),
            p.i32(),
            p.i32(),
            p.range(0, 1),
            p.range(0, 1),
            p.range(0, 1),
            p.range(0, 1),
            p.range(0, 2),
        ];
        let bgcolor = p.i32() as u32;
        diff("mux_demux_api", "mux_edit", || cref::mux_edit(data, &flags, &ints, bgcolor), || ops_mux::mux_edit(data, &flags, &ints, bgcolor));
    }
}

// ---------------------------------------------------------------------------------------------------------
// huffman_fuzzer

pub mod huffman {
    use super::*;
    pub fn fuzz_one(data: &[u8]) {
        diff("huffman", "read_huffman_codes", || cref::huffman(data), || ops_enc::huffman(data));
    }
}

// ---------------------------------------------------------------------------------------------------------
// webp_info_fuzzer / anim_util_fuzzer / imageio_fuzzer

#[cfg(feature = "imageio")]
pub mod webp_info {
    use super::*;
    pub fn fuzz_one(data: &[u8]) {
        diff(
            "webp_info",
            "analyze",
            || cref::webpinfo(data),
            || {
                let mut o = Obs::new();
                for x in webp_tools::webpinfo::analyze_for_fuzz(data) {
                    o.p("webpinfo", x);
                }
                o
            },
        );
    }
}

#[cfg(feature = "imageio")]
pub mod anim_util {
    use super::*;
    use webp_imageio::anim_util::{read_animated_image_from_memory, AnimatedImage};

    pub fn fuzz_one(data: &[u8]) {
        if imageio::too_big_any(data) {
            return;
        }
        let gif = data.len() >= 3 && &data[..3] == b"GIF";
        if gif && gif_too_big(data) {
            return;
        }
        if !gif {
            if let Some(dm) = webp_demux(data) {
                let cw = webp_demux_get_i(&dm, FormatFeature::CanvasWidth) as u64;
                let ch = webp_demux_get_i(&dm, FormatFeature::CanvasHeight) as u64;
                let n = webp_demux_get_i(&dm, FormatFeature::FrameCount);
                if n > FUZZ_FRAME_LIMIT as u32 || cw * ch * n as u64 > FUZZ_PX_LIMIT {
                    return;
                }
                for i in 0..n {
                    let mut it = WebPIterator::default();
                    if !webp_demux_get_frame(&dm, i as i32 + 1, &mut it) {
                        return;
                    }
                    match webp_get_info(it.fragment) {
                        Some((w, h)) if (w as u64) * (h as u64) <= FUZZ_PX_LIMIT => {}
                        _ => return,
                    }
                }
            }
        }
        let port = || {
            let mut img = AnimatedImage::default();
            let ok = read_animated_image_from_memory("random_file", data, &mut img, false, None);
            let mut o = Obs::new();
            o.b("ok", ok);
            if ok {
                o.p("format", img.format as i32);
                o.p("canvas_width", img.canvas_width);
                o.p("canvas_height", img.canvas_height);
                o.p("bgcolor", img.bgcolor);
                o.p("loop_count", img.loop_count);
                o.p("num_frames", img.num_frames());
                for f in &img.frames {
                    o.p("duration", f.duration);
                    o.b("key", f.is_key_frame);
                    o.bytes("rgba", &f.rgba);
                }
            }
            o
        };
        if gif {
            // the C side is built without giflib: the GIF reader is only checked for panics
            solo("anim_util", "gif", || {
                port();
            });
        } else {
            diff("anim_util", "read", || cref::anim_util(data), port);
        }
    }

    /// Upstream's GIF preflight: canvas, frame and raster sizes are bounded before decoding.
    fn gif_too_big(data: &[u8]) -> bool {
        let size = data.len();
        if size < 13 {
            return true;
        }
        let mut cw = data[6] as u64 | ((data[7] as u64) << 8);
        let mut ch = data[8] as u64 | ((data[9] as u64) << 8);
        if cw * ch > FUZZ_PX_LIMIT {
            return true;
        }
        let mut off = 13usize;
        if data[10] & 0x80 != 0 {
            off += 3 * (1usize << ((data[10] & 7) + 1));
        }
        let (mut frames, mut total) = (0u64, 0u64);
        while off < size && data[off] != 0x3b {
            if data[off] == 0x21 {
                if off + 2 > size {
                    return true;
                }
                off += 2;
                while off < size && data[off] != 0 {
                    off += 1 + data[off] as usize;
                }
                if off >= size {
                    return true;
                }
                off += 1;
            } else if data[off] == 0x2c {
                if off + 10 > size {
                    return true;
                }
                let g = |i: usize| data[off + i] as u64 | ((data[off + i + 1] as u64) << 8);
                let (left, top, w, h) = (g(1), g(3), g(5), g(7));
                let packed = data[off + 9];
                frames += 1;
                if frames == 1 && (cw == 0 || ch == 0) {
                    cw = w;
                    ch = h;
                }
                total += w * h;
                if frames > FUZZ_FRAME_LIMIT as u64
                    || w * h > FUZZ_PX_LIMIT
                    || (left + w) * (top + h) > FUZZ_PX_LIMIT
                    || total > FUZZ_PX_LIMIT
                    || cw * ch * frames > FUZZ_PX_LIMIT
                {
                    return true;
                }
                off += 10;
                if packed & 0x80 != 0 {
                    off += 3 * (1usize << ((packed & 7) + 1));
                }
                if off >= size {
                    return true;
                }
                off += 1;
                while off < size && data[off] != 0 {
                    off += 1 + data[off] as usize;
                }
                if off >= size {
                    return true;
                }
                off += 1;
            } else {
                return true;
            }
        }
        false
    }
}

#[cfg(feature = "imageio")]
pub mod imageio {
    use super::*;
    use webp::enc::picture::webp_picture_init;
    use webp_imageio::image_dec::*;
    use webp_imageio::metadata::Metadata;

    /// `IsImageTooBig` over every reader's dimension probe.
    pub fn too_big_any(d: &[u8]) -> bool {
        let dims = webp_imageio::jpegdec::read_jpeg_dimensions(d)
            .or_else(|| webp_get_info(d))
            .or_else(|| webp_imageio::pngdec::read_png_dimensions(d))
            .or_else(|| webp_imageio::pnmdec::read_pnm_dimensions(d))
            .or_else(|| webp_imageio::tiffdec::read_tiff_dimensions(d));
        if let Some((w, h)) = dims {
            if w <= 0 || h <= 0 {
                return false;
            }
            let cw = (w as u64).div_ceil(8) * 8;
            let ch = (h as u64).div_ceil(8) * 8;
            return cw > FUZZ_PX_LIMIT || ch > FUZZ_PX_LIMIT || cw * ch > FUZZ_PX_LIMIT;
        }
        false
    }

    fn flat(img: Option<webp_imageio::oracle::CImage>) -> Vec<u64> {
        let mut o = Obs::new();
        o.b("ok", img.is_some());
        if let Some(i) = img {
            o.p("w", i.width);
            o.p("h", i.height);
            o.b("use_argb", i.use_argb);
            o.p("cs", i.colorspace);
            let argb: Vec<u8> = i.argb.iter().flat_map(|x| x.to_ne_bytes()).collect();
            o.bytes("argb", &argb);
            o.bytes("y", &i.y);
            o.bytes("u", &i.u);
            o.bytes("v", &i.v);
            o.bytes("a", &i.a);
            o.bytes("exif", &i.exif);
            o.bytes("iccp", &i.iccp);
            o.bytes("xmp", &i.xmp);
        }
        o.v
    }

    fn port_read(data: &[u8], keep_alpha: bool, use_argb: bool) -> Option<webp_imageio::oracle::CImage> {
        use webp_imageio::oracle::CImage;
        let mut pic = webp_picture_init();
        let mut meta = Metadata::default();
        if !webp_read_image(data, &mut pic, keep_alpha, use_argb, Some(&mut meta)) {
            return None;
        }
        let (w, h) = (pic.width as usize, pic.height as usize);
        let mut img = CImage {
            width: pic.width,
            height: pic.height,
            use_argb: pic.use_argb != 0,
            colorspace: pic.colorspace,
            argb: vec![],
            y: vec![],
            u: vec![],
            v: vec![],
            a: vec![],
            exif: meta.exif.bytes.clone(),
            iccp: meta.iccp.bytes.clone(),
            xmp: meta.xmp.bytes.clone(),
        };
        if pic.use_argb != 0 {
            for y in 0..h {
                img.argb.extend_from_slice(&pic.argb.read()[y * pic.argb_stride as usize..][..w]);
            }
        } else {
            let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
            for y in 0..h {
                img.y.extend_from_slice(&pic.y.read()[y * pic.y_stride as usize..][..w]);
            }
            for y in 0..uh {
                img.u.extend_from_slice(&pic.u.read()[y * pic.uv_stride as usize..][..uw]);
                img.v.extend_from_slice(&pic.v.read()[y * pic.uv_stride as usize..][..uw]);
            }
            if !pic.a.is_empty() {
                for y in 0..h {
                    img.a.extend_from_slice(&pic.a.read()[y * pic.a_stride as usize..][..w]);
                }
            }
        }
        Some(img)
    }

    pub fn fuzz_one(data: &[u8]) {
        if too_big_any(data) {
            return;
        }
        let mut p = Params::from_data(data, 13);
        let keep_alpha = p.bool();
        let use_argb = p.bool();
        let fmt = p.range(0, 5);
        let kind = webp_guess_image_type(data);
        // Differential comparison through the sniffing reader where the C readers exist in this build.
        // JPEG is excluded (not bit-exact with libjpeg by design), PNG needs the `codecs` feature, TIFF has no
        // C oracle at all.
        let comparable = match kind {
            WebPInputFileFormat::Webp | WebPInputFileFormat::Pnm | WebPInputFileFormat::Unsupported => true,
            WebPInputFileFormat::Png => cfg!(feature = "codecs"),
            _ => false,
        };
        if comparable {
            diff(
                "imageio",
                "read",
                || flat(webp_imageio::oracle::read_image(data, keep_alpha, use_argb, true)),
                || {
                    let mut o = Obs::new();
                    o.v = flat(port_read(data, keep_alpha, use_argb));
                    o.labels = vec!["imageio"; o.v.len()];
                    o
                },
            );
        } else {
            solo("imageio", "read", || {
                let _ = port_read(data, keep_alpha, use_argb);
            });
        }
        // explicit reader for any format (upstream picks the reader by format, including mismatching ones)
        let f = [
            WebPInputFileFormat::Png,
            WebPInputFileFormat::Jpeg,
            WebPInputFileFormat::Tiff,
            WebPInputFileFormat::Webp,
            WebPInputFileFormat::Pnm,
            WebPInputFileFormat::Unsupported,
        ][fmt as usize];
        solo("imageio", "explicit_reader", || {
            let mut pic = webp_picture_init();
            pic.use_argb = use_argb as i32;
            let mut meta = Metadata::default();
            let _ = webp_get_image_reader(f)(data, &mut pic, keep_alpha, Some(&mut meta));
        });
    }
}

// ---------------------------------------------------------------------------------------------------------
// Encoder-side inputs (shared by enc / enc_dec / animencoder)

pub mod encin {
    use super::*;
    use crate::ops_enc::PicInput;

    // Upstream's img_*.h seed images, converted to RGBA byte files at build time (see build.rs).
    static IMG_ALPHA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/img_alpha_32x32.rgba"));
    static IMG_GRID: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/img_grid_16x16.rgba"));
    static IMG_PEAK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/img_peak_128x128.rgba"));

    /// Picture dimensions: mostly small, sometimes up to a few hundred pixels per side, bounded by `max_px`.
    pub fn dims(r: &mut Reader, max_px: i32) -> (i32, i32) {
        loop {
            let (w, h) = match r.range(0, 3) {
                0 => (r.range(1, 17), r.range(1, 17)),
                1 => (r.range(1, 64), r.range(1, 64)),
                2 => (r.range(1, 256), r.range(1, 40)),
                _ => (r.range(1, 40), r.range(1, 256)),
            };
            if w * h <= max_px {
                return (w, h);
            }
            if r.pos > r.data.len() + 8 {
                return (16, 16);
            }
        }
    }

    pub fn read_pic(r: &mut Reader, max_px: i32) -> PicInput {
        let kind = r.range(0, 5);
        let (w, h) = dims(r, max_px);
        let (wu, hu) = (w as usize, h as usize);
        let (uw, uh) = (wu.div_ceil(2), hu.div_ceil(2));
        let rest = r.rest();
        let mut cy = Cycle(rest, 0);
        match kind {
            0 => {
                // tiled seed image
                let (img, iw, ih) = match r.range(0, 2) {
                    0 => (IMG_ALPHA, 32usize, 32usize),
                    1 => (IMG_GRID, 16, 16),
                    _ => (IMG_PEAK, 128, 128),
                };
                let (ox, oy) = (r.u8() as usize, r.u8() as usize);
                let mut argb = Vec::with_capacity(wu * hu);
                for y in 0..hu {
                    for x in 0..wu {
                        let i = (((y + oy) % ih) * iw + (x + ox) % iw) * 4;
                        let (rr, g, b, a) = (img[i] as u32, img[i + 1] as u32, img[i + 2] as u32, img[i + 3] as u32);
                        argb.push((a << 24) | (rr << 16) | (g << 8) | b);
                    }
                }
                PicInput::Argb { w, h, argb }
            }
            1 => PicInput::Argb { w, h, argb: (0..wu * hu).map(|_| u32::from_le_bytes([cy.next(), cy.next(), cy.next(), cy.next()])).collect() },
            2 | 3 => {
                let y: Vec<u8> = (0..wu * hu).map(|_| cy.next()).collect();
                let u: Vec<u8> = (0..uw * uh).map(|_| cy.next()).collect();
                let v: Vec<u8> = (0..uw * uh).map(|_| cy.next()).collect();
                let a: Vec<u8> = if kind == 3 { (0..wu * hu).map(|_| cy.next()).collect() } else { vec![] };
                PicInput::Yuv { w, h, y, u, v, a }
            }
            _ => {
                let use_argb = r.bool();
                PicInput::Import { w, h, use_argb, rgba: (0..wu * hu * 4).map(|_| cy.next()).collect() }
            }
        }
    }

    /// 29-int configuration (floats as bit patterns) in the ranges `ArbitraryWebPConfig` produces; always
    /// valid for `WebPValidateConfig`.
    pub fn read_config(r: &mut Reader, small: bool) -> [i32; 29] {
        let f = |x: f32| x.to_bits() as i32;
        let lossless = r.range(0, 1);
        let q = match r.range(0, 5) {
            0 => 0.0,
            1 => 100.0,
            _ => r.u8() as f32 * 100.0 / 255.0,
        };
        let method = r.range(0, 6);
        let image_hint = r.range(0, 3);
        let target_size = if small && r.range(0, 3) == 0 { r.range(1, 3000) } else { 0 };
        let target_psnr = if small && r.range(0, 3) == 0 { r.range(25, 50) as f32 } else { 0.0 };
        let segments = r.range(1, 4);
        let sns = r.range(0, 100);
        let fs = r.range(0, 100);
        let sharp = r.range(0, 7);
        let ftype = r.range(0, 1);
        let autof = r.range(0, 1);
        let acomp = r.range(0, 1);
        let afilt = r.range(0, 2);
        let aq = r.range(0, 100);
        let pass = r.range(1, 10);
        let pre = r.range(0, 7);
        let parts = r.range(0, 3);
        let plimit = r.range(0, 100);
        let emu = r.range(0, 1);
        let tl = r.range(0, 1);
        let lm = r.range(0, 1);
        let nl = if r.bool() { 100 } else { r.range(0, 100) };
        let exact = r.range(0, 1);
        let dp = 0;
        let sy = r.range(0, 1);
        let qmin = r.range(0, 100);
        let qmax = r.range(qmin, 100);
        [
            lossless, f(q), method, image_hint, target_size, f(target_psnr), segments, sns, fs, sharp, ftype, autof, acomp, afilt, aq, pass, 0, pre,
            parts, plimit, emu, tl, lm, nl, exact, dp, sy, qmin, qmax,
        ]
    }

    pub fn read_cs(r: &mut Reader) -> [i32; 6] {
        [r.range(0, 1), r.range(0, 1), r.range(1, 8), r.range(1, 8), r.range(1, 8), r.range(1, 8)]
    }
}

// ---------------------------------------------------------------------------------------------------------
// enc_fuzzer

pub mod enc {
    use super::*;
    use crate::ops_enc::PicInput;

    pub fn fuzz_one(data: &[u8]) {
        let mut r = Reader::new(data);
        let cfg_first = r.bool();
        let _ = cfg_first;
        let cfg_small = r.bool();
        let cfg = encin::read_config(&mut r, cfg_small);
        let cs = encin::read_cs(&mut r);
        let (px, mut tail) = (1 << 16, Reader::new(data));
        tail.pos = r.pos;
        let pic = encin::read_pic(&mut tail, px);
        let (w, h) = pic.dims();
        let _ = (w, h);
        diff("enc", "encode", || cref::encode(&pic.spec(), &cfg, &cs), || ops_enc::encode(&pic, &cfg, &cs).obs);
        // SIMD and scalar paths of the port produce the same observation (upstream: CompareEncodeOptimizations)
        let a = ops_enc::encode(&pic, &cfg, &cs).obs;
        let b = other_leg(|| ops_enc::encode(&pic, &cfg, &cs).obs);
        check("enc", "encoder output differs between SIMD levels", a.v == b.v);
        extras(&mut tail, &pic);
    }

    /// WebPPlaneDistortion and WebPPictureHasTransparency with strided buffers.
    fn extras(r: &mut Reader, pic: &PicInput) {
        let (w, h) = (r.range(1, 48), r.range(1, 48));
        let step = r.range(1, 4) as usize;
        let ss = w as usize * step + r.range(0, 5) as usize;
        let rs = w as usize * step + r.range(0, 5) as usize;
        let need = |stride: usize| (h as usize - 1) * stride + (w as usize - 1) * step + 1;
        let mut cy = Cycle(r.rest(), 7);
        let src: Vec<u8> = (0..need(ss)).map(|_| cy.next()).collect();
        let rf: Vec<u8> = (0..need(rs)).map(|_| if cy.next() & 3 == 0 { cy.next() } else { 0 }).collect();
        let ty = r.range(0, 3);
        diff("enc", "plane_dist", || cref::plane_dist(&src, ss, &rf, rs, w, h, step, ty), || ops_enc::plane_dist(&src, ss, &rf, rs, w, h, step, ty));
        // HasTransparency on a freshly built buffer (positive strides)
        let use_argb = r.bool();
        let (tw, th) = (r.range(1, 24), r.range(1, 24));
        let abs = tw + r.range(0, 4);
        let total = (abs * th) as usize;
        let argb: Vec<u32> = (0..total).map(|_| u32::from_le_bytes([cy.next(), cy.next(), cy.next(), if cy.next() & 7 == 0 { cy.next() } else { 255 }])).collect();
        let alpha: Vec<u8> = (0..total).map(|_| if cy.next() & 7 == 0 { cy.next() } else { 255 }).collect();
        let z = std::ptr::null();
        let spec = cref::PicSpec {
            kind: 0,
            use_argb: use_argb as i32,
            colorspace: 0,
            w: tw,
            h: th,
            argb: argb.as_ptr(),
            y: z,
            u: z,
            v: z,
            a: alpha.as_ptr(),
            rgba: z,
        };
        diff(
            "enc",
            "has_transparency",
            || cref::has_transparency(&spec, abs, false),
            || ops_enc::has_transparency(use_argb, tw, th, abs, &argb, &alpha),
        );
        let _ = pic;
    }
}

// ---------------------------------------------------------------------------------------------------------
// enc_dec_fuzzer

pub mod enc_dec {
    use super::*;

    pub fn fuzz_one(data: &[u8]) {
        let mut r = Reader::new(data);
        let small = r.bool();
        let cfg = encin::read_config(&mut r, small);
        let cs = encin::read_cs(&mut r);
        let pic = encin::read_pic(&mut r, 1 << 16);
        let enc = ops_enc::encode(&pic, &cfg, &cs);
        let Some(bytes) = enc.bytes.as_ref() else { return };
        // The produced stream decodes, to the encoded size.
        let mut f = WebPBitstreamFeatures::default();
        check("enc_dec", "own output has no valid headers", webp_get_features(bytes, &mut f) == VP8StatusCode::Ok);
        check("enc_dec", "decoded size differs from encoded size", f.width == enc.width && f.height == enc.height);
        let opts = [0i32; 14];
        diff("enc_dec", "decode_of_own_output", || cref::decode(bytes, &opts, MODE_RGBA), || ops_dec::decode(bytes, &opts, MODE_RGBA));
        let Some((st, buf)) = ops_dec::decode_full(bytes, &opts, MODE_RGBA).1 else { return };
        check("enc_dec", "own output does not decode", st == VP8StatusCode::Ok);
        // Lossless encoding of an ARGB picture is exact where the pixel is visible (exact=0) or everywhere
        // (exact=1), when no near-lossless pre-processing is requested.
        if cfg[0] != 0 && cfg[23] == 100 {
            if let Some(src) = &enc.src_argb {
                let rgba = &buf.rgba;
                let (w, h) = (enc.width as usize, enc.height as usize);
                for y in 0..h {
                    for x in 0..w {
                        let a = src[y * w + x];
                        let o = rgba.offset + y * rgba.stride as usize + x * 4;
                        let got = &rgba.rgba[o..o + 4];
                        let want = [(a >> 16) as u8, (a >> 8) as u8, a as u8, (a >> 24) as u8];
                        let ok = if cfg[24] != 0 || want[3] != 0 { got == want } else { got[3] == 0 };
                        check("enc_dec", "lossless round trip is not exact", ok);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// animencoder_fuzzer

pub mod animencoder {
    use super::*;
    use crate::ops_enc::{Frame, PicInput};

    pub fn fuzz_one(data: &[u8]) {
        let mut r = Reader::new(data);
        let minimize = r.bool();
        let kmin = r.range(0, 8);
        let kmax = kmin + r.range(0, 8);
        let mixed = r.bool();
        let n = r.range(1, 4) as usize;
        let mut frames: Vec<Frame> = Vec::new();
        for _ in 0..n {
            let small = r.bool();
            let cfg = encin::read_config(&mut r, small);
            let cs = encin::read_cs(&mut r);
            let timestamp = r.range(0, 300);
            let pic: PicInput = encin::read_pic(&mut r, 24 * 24);
            frames.push(Frame { pic, timestamp, cfg, cs });
        }
        let specs: Vec<cref::FrameSpec> = frames.iter().map(|f| f.c_spec()).collect();
        diff("animencoder", "animenc", || cref::animenc(minimize, kmin, kmax, mixed, &specs), || ops_enc::animenc(minimize, kmin, kmax, mixed, &frames));
        let a = ops_enc::animenc(minimize, kmin, kmax, mixed, &frames);
        let b = other_leg(|| ops_enc::animenc(minimize, kmin, kmax, mixed, &frames));
        check("animencoder", "anim encoder output differs between SIMD levels", a.v == b.v);
    }
}

// ---------------------------------------------------------------------------------------------------------
// sharpyuv_fuzzer

pub mod sharpyuv {
    use super::*;
    use webp::sharpyuv::sharpyuv::*;

    const TRANSFERS: [i32; 16] = [
        K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT470M,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT470BG,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT601,
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE240,
        K_SHARP_YUV_TRANSFER_FUNCTION_LINEAR,
        K_SHARP_YUV_TRANSFER_FUNCTION_LOG100,
        K_SHARP_YUV_TRANSFER_FUNCTION_LOG100_SQRT10,
        K_SHARP_YUV_TRANSFER_FUNCTION_IEC61966,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT1361,
        K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_10BIT,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_12BIT,
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE2084,
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE428,
        K_SHARP_YUV_TRANSFER_FUNCTION_HLG,
    ];

    pub fn fuzz_one(data: &[u8]) {
        let mut r = Reader::new(data);
        let (w, h) = match r.range(0, 2) {
            0 => (r.range(1, 8), r.range(1, 8)),
            1 => (r.range(1, 64), r.range(1, 64)),
            _ => (r.range(1, 200), r.range(1, 30)),
        };
        let rgb_bd = [8, 10, 12, 16][r.range(0, 3) as usize];
        let yuv_bd = [8, 10, 12][r.range(0, 2) as usize];
        let matrix = r.range(0, 4);
        let transfer = TRANSFERS[r.range(0, 15) as usize];
        let mut cy = Cycle(r.rest(), 0);
        let mask = ((1u32 << rgb_bd) - 1) as u16;
        let n = (w * h) as usize;
        let plane = |cy: &mut Cycle| -> Vec<u16> { (0..n).map(|_| u16::from_le_bytes([cy.next(), cy.next()]) & mask).collect() };
        let (pr, pg, pb) = (plane(&mut cy), plane(&mut cy), plane(&mut cy));
        diff(
            "sharpyuv",
            "convert",
            || cref::sharpyuv(w, h, rgb_bd, yuv_bd, &pr, &pg, &pb, matrix, transfer),
            || ops_enc::sharpyuv(w, h, rgb_bd, yuv_bd, &pr, &pg, &pb, matrix, transfer).0,
        );
        let (o1, planes) = ops_enc::sharpyuv(w, h, rgb_bd, yuv_bd, &pr, &pg, &pb, matrix, transfer);
        let (o2, _) = other_leg(|| ops_enc::sharpyuv(w, h, rgb_bd, yuv_bd, &pr, &pg, &pb, matrix, transfer));
        check("sharpyuv", "output differs between SIMD levels", o1.v == o2.v);
        if let Some(p) = planes {
            if yuv_bd > 8 {
                let max = (1u32 << yuv_bd) - 1;
                for pl in &p {
                    for c in pl.chunks(2) {
                        check("sharpyuv", "sample exceeds the output bit depth", c.len() == 2 && u16::from_ne_bytes([c[0], c[1]]) as u32 <= max);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Registry

/// A harness: its upstream name, the entry point and whether it is available in this build.
pub struct Harness {
    pub name: &'static str,
    pub fuzz_one: fn(&[u8]),
    /// Nominal cost class: the driver scales iteration counts for the slow encoder harnesses.
    pub slow: bool,
}

pub fn all() -> Vec<Harness> {
    let mut v = vec![
        Harness { name: "dec", fuzz_one: dec::fuzz_one, slow: false },
        Harness { name: "simple_api", fuzz_one: simple_api::fuzz_one, slow: false },
        Harness { name: "advanced_api", fuzz_one: advanced_api::fuzz_one, slow: false },
        Harness { name: "animation_api", fuzz_one: animation_api::fuzz_one, slow: false },
        Harness { name: "animdecoder", fuzz_one: animdecoder::fuzz_one, slow: false },
        Harness { name: "mux_demux_api", fuzz_one: mux_demux_api::fuzz_one, slow: false },
        Harness { name: "huffman", fuzz_one: huffman::fuzz_one, slow: false },
        Harness { name: "enc", fuzz_one: enc::fuzz_one, slow: true },
        Harness { name: "enc_dec", fuzz_one: enc_dec::fuzz_one, slow: true },
        Harness { name: "animencoder", fuzz_one: animencoder::fuzz_one, slow: true },
        Harness { name: "sharpyuv", fuzz_one: sharpyuv::fuzz_one, slow: false },
    ];
    #[cfg(feature = "imageio")]
    {
        v.push(Harness { name: "webp_info", fuzz_one: webp_info::fuzz_one, slow: false });
        v.push(Harness { name: "anim_util", fuzz_one: anim_util::fuzz_one, slow: false });
        v.push(Harness { name: "imageio", fuzz_one: imageio::fuzz_one, slow: false });
    }
    v
}

pub fn by_name(name: &str) -> Option<Harness> {
    all().into_iter().find(|h| h.name == name)
}
