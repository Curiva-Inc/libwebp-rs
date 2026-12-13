//! Differential tests: `webp::demux::anim_decode` against the original C `anim_decode.c`.
//!
//! The still-image decoder of the port is not available yet (dec-api), so the animation state machine is driven
//! with the ORIGINAL decoder (`webp_oracle::decode`) as the per-frame decode callback. This checks blending,
//! disposal, key-frame logic, dirty rectangles, timestamps and Reset; it does not check the port's pixel decoder.
mod demux_common;
use demux_common::*;
use webp::demux::anim_decode::*;
use webp::types::VP8StatusCode;
use webp_difftest::{image, oracle_encode, Alpha, Kind, Rng};
use webp_oracle as oracle;

extern "C" {
    fn shim_anim_blend_pixel_non_premult(s: u32, d: u32) -> u32;
    fn shim_anim_blend_pixel_premult(s: u32, d: u32) -> u32;
    fn shim_anim_blend_row_non_premult(s: *mut u32, d: *const u32, n: i32);
    fn shim_anim_blend_row_premult(s: *mut u32, d: *const u32, n: i32);
    fn shim_anim_is_key_frame(
        cur: *const i32,
        prev: *const i32,
        prev_was_key: i32,
        cw: i32,
        ch: i32,
    ) -> i32;
    fn shim_anim_find_blend_range(src: *const i32, dst: *const i32, canvas_y: i32, out4: *mut i32);
    fn shim_anim_zero_fill(buf: *mut u8, stride: i32, x: i32, y: i32, w: i32, h: i32);
    fn shim_anim_copy_rect(
        src: *const u8,
        stride: i32,
        dst: *mut u8,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    );
    fn shim_anim_decode(
        data: *const u8,
        size: usize,
        mode: i32,
        hdr: *mut u32,
        canvas_out: *mut u8,
        cap: usize,
        ts: *mut i32,
        ts_cap: usize,
        counts: *mut i32,
    ) -> i32;
}

fn to_bytes(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn anim_blend_pixels() {
    let mut rng = Rng(0xfeed_beef_1234_5678);
    let mut n = 0usize;
    for i in 0..400_000u32 {
        let (mut s, mut d) = (rng.next() as u32, rng.next() as u32);
        // bias alpha values to the interesting edges
        match i % 5 {
            0 => s &= 0x00ff_ffff,
            1 => s |= 0xff00_0000,
            2 => d &= 0x00ff_ffff,
            3 => d |= 0xff00_0000,
            _ => {}
        }
        let (c1, c2) = unsafe {
            (
                shim_anim_blend_pixel_non_premult(s, d),
                shim_anim_blend_pixel_premult(s, d),
            )
        };
        assert_eq!(
            blend_pixel_non_premult(s, d),
            c1,
            "non-premult {s:08x} over {d:08x}"
        );
        assert_eq!(
            blend_pixel_premult(s, d),
            c2,
            "premult {s:08x} over {d:08x}"
        );
        n += 2;
    }
    // exhaustive over (src alpha, dst alpha) with fixed colours
    for sa in 0..256u32 {
        for da in 0..256u32 {
            let (s, d) = (0x4080c0u32 | (sa << 24), 0xd0a030u32 | (da << 24));
            let (c1, c2) = unsafe {
                (
                    shim_anim_blend_pixel_non_premult(s, d),
                    shim_anim_blend_pixel_premult(s, d),
                )
            };
            assert_eq!(blend_pixel_non_premult(s, d), c1);
            assert_eq!(blend_pixel_premult(s, d), c2);
            n += 2;
        }
    }
    println!("anim_blend_pixels: {n} differential cases matched");
}

#[test]
fn anim_blend_rows_and_geometry() {
    let mut rng = Rng(0x0bad_cafe_0001);
    let mut n = 0usize;
    for _ in 0..3000 {
        let len = 1 + rng.range(40) as usize;
        let src: Vec<u32> = (0..len).map(|_| rng.next() as u32).collect();
        let dst: Vec<u32> = (0..len).map(|_| rng.next() as u32).collect();
        for premult in [false, true] {
            let mut cs = src.clone();
            unsafe {
                if premult {
                    shim_anim_blend_row_premult(cs.as_mut_ptr(), dst.as_ptr(), len as i32)
                } else {
                    shim_anim_blend_row_non_premult(cs.as_mut_ptr(), dst.as_ptr(), len as i32)
                }
            }
            let mut rs = to_bytes(&src);
            let rd = to_bytes(&dst);
            if premult {
                blend_pixel_row_premult(&mut rs, &rd)
            } else {
                blend_pixel_row_non_premult(&mut rs, &rd)
            }
            assert_eq!(rs, to_bytes(&cs), "blend row premult={premult}");
            n += 1;
        }
    }
    // geometry helpers
    let it = |rng: &mut Rng| -> [i32; 8] {
        [
            1 + rng.range(4) as i32,
            2 * rng.range(8) as i32,
            2 * rng.range(8) as i32,
            1 + rng.range(20) as i32,
            1 + rng.range(20) as i32,
            rng.range(2) as i32,
            rng.range(2) as i32,
            rng.range(2) as i32,
        ]
    };
    let info = |a: &[i32; 8]| IterInfo {
        frame_num: a[0],
        x_offset: a[1],
        y_offset: a[2],
        width: a[3],
        height: a[4],
        has_alpha: a[5],
        dispose_method: if a[6] == 1 {
            webp::demux::demux::MuxAnimDispose::Background
        } else {
            webp::demux::demux::MuxAnimDispose::None
        },
        blend_method: if a[7] == 1 {
            webp::demux::demux::MuxAnimBlend::NoBlend
        } else {
            webp::demux::demux::MuxAnimBlend::Blend
        },
    };
    for _ in 0..200_000 {
        let (a, b) = (it(&mut rng), it(&mut rng));
        let (cw, ch) = (16 + rng.range(8) as i32, 16 + rng.range(8) as i32);
        let wk = rng.range(2) as i32;
        let c = unsafe { shim_anim_is_key_frame(a.as_ptr(), b.as_ptr(), wk, cw, ch) } != 0;
        assert_eq!(
            is_key_frame(&info(&a), &info(&b), wk != 0, cw, ch),
            c,
            "{a:?} {b:?}"
        );
        let y = a[2] + rng.range(a[4] as u32) as i32;
        let mut out = [0i32; 4];
        unsafe { shim_anim_find_blend_range(a.as_ptr(), b.as_ptr(), y, out.as_mut_ptr()) };
        let (l1, w1, l2, w2) = find_blend_range_at_row(&info(&a), &info(&b), y);
        assert_eq!([l1, w1, l2, w2], out, "{a:?} {b:?} y={y}");
        n += 2;
    }
    // rect copy / zero fill on a small canvas
    for _ in 0..20_000 {
        let (cw, ch) = (1 + rng.range(24) as i32, 1 + rng.range(24) as i32);
        let stride = cw * 4;
        let canvas: Vec<u8> = (0..(stride * ch) as usize).map(|_| rng.byte()).collect();
        let (x, y) = (rng.range(cw as u32) as i32, rng.range(ch as u32) as i32);
        let (w, h) = (
            1 + rng.range((cw - x) as u32) as i32,
            1 + rng.range((ch - y) as u32) as i32,
        );
        let (mut c1, mut c2) = (canvas.clone(), canvas.clone());
        unsafe { shim_anim_zero_fill(c1.as_mut_ptr(), stride, x, y, w, h) };
        zero_fill_frame_rect(&mut c2, stride, x, y, w, h);
        assert_eq!(c1, c2, "zero fill");
        let (mut d1, mut d2) = (
            vec![0u8; (w * h * 4) as usize],
            vec![0u8; (w * h * 4) as usize],
        );
        unsafe { shim_anim_copy_rect(canvas.as_ptr(), stride, d1.as_mut_ptr(), x, y, w, h) };
        copy_from_canvas_rect(&canvas, stride, &mut d2, x, y, w, h);
        assert_eq!(d1, d2, "copy rect");
        n += 2;
    }
    println!("anim_blend_rows_and_geometry: {n} differential cases matched");
}

// ---- end-to-end animations -------------------------------------------------------------------------------------

/// The chunks that make up a still image, with the RIFF and VP8X parts removed (what an ANMF payload carries).
fn image_chunks(webp: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = 12;
    while p + 8 <= webp.len() {
        let sz = u32::from_le_bytes(webp[p + 4..p + 8].try_into().unwrap()) as usize;
        let end = (p + 8 + sz + (sz & 1)).min(webp.len());
        if &webp[p..p + 4] != b"VP8X" {
            out.extend_from_slice(&webp[p..end]);
        }
        p = end;
    }
    out
}

fn make_animation(rng: &mut Rng, seed: u64) -> Vec<u8> {
    let (cw, ch) = (24 + 2 * rng.range(20), 24 + 2 * rng.range(20));
    let nframes = 1 + rng.range(6);
    let kinds = [
        Kind::Gradient,
        Kind::Noise,
        Kind::Checker,
        Kind::Blocks,
        Kind::Photo,
        Kind::Flat,
    ];
    let alphas = [Alpha::Opaque, Alpha::Binary, Alpha::Smooth, Alpha::Noisy];
    let mut frames = Vec::new();
    for i in 0..nframes {
        let full = rng.range(4) == 0;
        let (w, h) = if full {
            (cw, ch)
        } else {
            (1 + rng.range(cw - 1), 1 + rng.range(ch - 1))
        };
        let (x, y) = if full {
            (0, 0)
        } else {
            (
                2 * rng.range((cw - w) / 2 + 1),
                2 * rng.range((ch - h) / 2 + 1),
            )
        };
        let k = kinds[rng.range(kinds.len() as u32) as usize];
        let a = alphas[rng.range(alphas.len() as u32) as usize];
        let img = image(k, a, w as usize, h as usize, seed * 31 + i as u64);
        let params: Vec<i32> = if rng.range(2) == 0 {
            vec![1, 5000, 3]
        } else {
            vec![0, 7500, 3]
        };
        let Some(enc) = oracle_encode(&img, w as usize, h as usize, &params) else {
            continue;
        };
        let flags = (rng.range(2) | (rng.range(2) << 1)) as u8;
        frames.push(anmf(
            x,
            y,
            w,
            h,
            rng.range(500),
            flags,
            &[image_chunks(&enc)],
        ));
    }
    let mut c = vec![
        vp8x(F_ANIM | F_ALPHA, cw, ch),
        anim(rng.next() as u32, rng.range(5) as u16),
    ];
    c.extend(frames);
    riff(&c)
}

fn c_anim(data: &[u8], mode: i32) -> Option<([u32; 5], [i32; 2], Vec<i32>, Vec<u8>)> {
    let mut hdr = [0u32; 5];
    let mut out = vec![0u8; 1 << 26];
    let mut ts = vec![0i32; 256];
    let mut counts = [0i32; 2];
    let r = unsafe {
        shim_anim_decode(
            data.as_ptr(),
            data.len(),
            mode,
            hdr.as_mut_ptr(),
            out.as_mut_ptr(),
            out.len(),
            ts.as_mut_ptr(),
            ts.len(),
            counts.as_mut_ptr(),
        )
    };
    if r == -1 {
        return None;
    }
    assert_eq!(r, 0);
    let frames = (counts[0] + counts[1]) as usize;
    let sz = (hdr[0] * hdr[1] * 4) as usize;
    out.truncate(frames * sz);
    ts.truncate(frames);
    Some((hdr, counts, ts, out))
}

/// The Rust anim decoder driven by the ORIGINAL still decoder.
fn rust_anim(data: &[u8], mode: i32) -> Option<([u32; 5], [i32; 2], Vec<i32>, Vec<u8>)> {
    let opt = WebPAnimDecoderOptions {
        color_mode: mode,
        use_threads: 0,
    };
    let mut dec = webp_anim_decoder_new(data, Some(&opt))?;
    let info = webp_anim_decoder_get_info(&dec);
    let hdr = [
        info.canvas_width,
        info.canvas_height,
        info.loop_count,
        info.bgcolor,
        info.frame_count,
    ];
    let (mut out, mut ts, mut counts) = (Vec::new(), Vec::new(), [0i32; 2]);
    for pass in 0..2 {
        while webp_anim_decoder_has_more_frames(&dec) {
            let mut oracle_decode = |d: &[u8], t: &mut FrameTarget| -> VP8StatusCode {
                let r = oracle::decode(d, mode, &[]);
                if r.status != 0 {
                    return match r.status {
                        3 => VP8StatusCode::BitstreamError,
                        4 => VP8StatusCode::UnsupportedFeature,
                        7 => VP8StatusCode::NotEnoughData,
                        _ => VP8StatusCode::InvalidParam,
                    };
                }
                let (w, h) = (r.width as usize, r.height as usize);
                for y in 0..h {
                    let o = t.offset + y * t.stride as usize;
                    t.rgba[o..o + w * 4].copy_from_slice(&r.bytes[y * w * 4..(y + 1) * w * 4]);
                }
                VP8StatusCode::Ok
            };
            let Some((buf, t)) = webp_anim_decoder_get_next_with(&mut dec, &mut oracle_decode)
            else {
                break;
            };
            out.extend_from_slice(buf);
            ts.push(t);
            counts[pass] += 1;
        }
        webp_anim_decoder_reset(&mut dec);
    }
    Some((hdr, counts, ts, out))
}

#[test]
fn anim_decode_matches_c() {
    let mut rng = Rng(0x00c0_ffee_1234_9876);
    let mut cases = 0usize;
    let mut total_frames = 0usize;
    for i in 0..60u64 {
        let f = make_animation(&mut rng, i + 1);
        for mode in [1, 3, 7, 8] {
            let c = c_anim(&f, mode);
            let r = rust_anim(&f, mode);
            match (&c, &r) {
                (None, None) => {}
                (Some(c), Some(r)) => {
                    assert_eq!(c.0, r.0, "anim#{i} mode {mode}: info");
                    assert_eq!(c.1, r.1, "anim#{i} mode {mode}: frame counts");
                    assert_eq!(c.2, r.2, "anim#{i} mode {mode}: timestamps");
                    assert!(c.3 == r.3, "anim#{i} mode {mode}: canvas bytes differ");
                    total_frames += (c.1[0] + c.1[1]) as usize;
                }
                _ => panic!(
                    "anim#{i} mode {mode}: creation differs C={} R={}",
                    c.is_some(),
                    r.is_some()
                ),
            }
            cases += 1;
        }
    }
    // creation failures: bad mode, garbage, truncated
    let f = make_animation(&mut rng, 999);
    for mode in [0, 2, 4, 5, 6, 9, 10, 11, 12, 13] {
        assert_eq!(
            c_anim(&f, mode).is_none(),
            rust_anim(&f, mode).is_none(),
            "mode {mode}"
        );
        cases += 1;
    }
    for n in (0..f.len()).step_by(7) {
        assert_eq!(
            c_anim(&f[..n], 1).is_none(),
            rust_anim(&f[..n], 1).is_none(),
            "prefix {n}"
        );
        cases += 1;
    }
    println!("anim_decode_matches_c: {cases} differential cases matched ({total_frames} frames compared)");
    assert!(total_frames > 100);
}

/// The Rust anim decoder with the PORT's own still decoder (`dec::webp::webp_decode`).
fn rust_anim_native(data: &[u8], mode: i32) -> Option<([u32; 5], [i32; 2], Vec<i32>, Vec<u8>)> {
    let opt = WebPAnimDecoderOptions {
        color_mode: mode,
        use_threads: 0,
    };
    let mut dec = webp_anim_decoder_new(data, Some(&opt))?;
    let info = webp_anim_decoder_get_info(&dec);
    let hdr = [
        info.canvas_width,
        info.canvas_height,
        info.loop_count,
        info.bgcolor,
        info.frame_count,
    ];
    let (mut out, mut ts, mut counts) = (Vec::new(), Vec::new(), [0i32; 2]);
    for pass in 0..2 {
        while webp_anim_decoder_has_more_frames(&dec) {
            let Some((buf, t)) = webp_anim_decoder_get_next(&mut dec) else {
                break;
            };
            out.extend_from_slice(buf);
            ts.push(t);
            counts[pass] += 1;
        }
        webp_anim_decoder_reset(&mut dec);
    }
    Some((hdr, counts, ts, out))
}

#[test]
#[ignore = "blocked: dec-api webp_decode does not decode VP8L yet (dec::webp TODO); run with --ignored once it does"]
fn anim_decode_native_matches_c() {
    let mut rng = Rng(0x00c0_ffee_1234_9876);
    let mut frames = 0usize;
    let mut cases = 0usize;
    for i in 0..60u64 {
        let f = make_animation(&mut rng, i + 1);
        for mode in [1, 3, 7, 8] {
            let c = c_anim(&f, mode).expect("C creation");
            let r = rust_anim_native(&f, mode).expect("Rust creation");
            assert_eq!(c.0, r.0, "anim#{i} mode {mode}: info");
            assert_eq!(c.1, r.1, "anim#{i} mode {mode}: frame counts");
            assert_eq!(c.2, r.2, "anim#{i} mode {mode}: timestamps");
            assert!(c.3 == r.3, "anim#{i} mode {mode}: canvas bytes differ");
            frames += (c.1[0] + c.1[1]) as usize;
            cases += 1;
        }
    }
    println!("anim_decode_native_matches_c: {cases} differential cases matched ({frames} frames compared)");
    assert!(frames > 100);
}
