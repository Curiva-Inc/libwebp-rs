//! Self-contained tests of the public API: encode with the port, decode with the port, check the result.
//!
//! These need no C oracle and no test corpus, so they run in a bare `cargo test -p libwebp-rs`. They do not show
//! exactness with the C library (that is `webp-difftest`'s job); they show that the documented entry points
//! work together and reject bad input.

use webp::dec::buffer::{WebPBitstreamFeatures, WebPDecoderConfig, MODE_BGRA, MODE_RGBA};
use webp::dec::idec::webp_i_new_decoder;
use webp::dec::webp::{
    decode_argb, decode_bgr, decode_bgra, decode_rgb, decode_rgb_into, decode_rgba, decode_rgba_into, decode_yuv,
    webp_decode, webp_get_features, webp_get_info, webp_init_decoder_config,
};
use webp::demux::anim_decode::{
    webp_anim_decoder_get_info, webp_anim_decoder_get_next, webp_anim_decoder_has_more_frames,
    webp_anim_decoder_new, webp_anim_decoder_reset,
};
use webp::demux::demux::{
    webp_demux, webp_demux_get_chunk, webp_demux_get_frame, webp_demux_get_i, webp_demux_next_frame, FormatFeature,
    WebPChunkIterator, WebPIterator,
};
use webp::enc::config::{webp_config_lossless_preset, webp_config_preset, webp_validate_config, WebPConfig};
use webp::enc::picture::{
    webp_encode_bgr, webp_encode_bgra, webp_encode_lossless_bgr, webp_encode_lossless_bgra,
    webp_encode_lossless_rgb, webp_encode_lossless_rgba, webp_encode_rgb, webp_encode_rgba, webp_picture_init,
    WebPPicture,
};
use webp::enc::picture_csp::webp_picture_import_rgba;
use webp::enc::picture_rescale::{webp_picture_crop, webp_picture_rescale};
use webp::enc::webp::webp_encode;
use webp::mux::anim_encode::{webp_anim_encoder_new, webp_anim_encoder_options_init, WebPAnimEncoderOptions};
use webp::mux::muxedit::{webp_mux_assemble, webp_mux_delete_chunk, webp_mux_set_chunk};
use webp::mux::muxread::{webp_mux_create, webp_mux_get_chunk, webp_mux_get_features};
use webp::mux::{WebPData, WebPMuxError};
use webp::types::{EncodingError, Preset, VP8StatusCode, ALPHA_FLAG, ANIMATION_FLAG, EXIF_FLAG, ICCP_FLAG};

// ---- test images ----

/// Smooth gradients plus a little deterministic noise: compresses like a photo, has no flat areas.
fn image(width: usize, height: usize, channels: usize, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2654435761).wrapping_add(1);
    let mut out = Vec::with_capacity(width * height * channels);
    for y in 0..height {
        for x in 0..width {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (state >> 28) as usize; // 0..16
            let px = [
                (x * 255 / width.max(2).saturating_sub(1).max(1) + noise).min(255) as u8,
                (y * 255 / height.max(2).saturating_sub(1).max(1) + noise).min(255) as u8,
                ((x + y) * 127 / (width + height) + noise).min(255) as u8,
                // Alpha: opaque left half, a ramp on the right, so both alpha paths are exercised.
                if x < width / 2 { 255 } else { (255 - (x - width / 2) * 255 / width.max(1)) as u8 },
            ];
            out.extend_from_slice(&px[..channels]);
        }
    }
    out
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sse: f64 = a.iter().zip(b).map(|(&p, &q)| (p as f64 - q as f64).powi(2)).sum();
    if sse == 0.0 {
        return 99.0;
    }
    10.0 * (255.0f64 * 255.0 * a.len() as f64 / sse).log10()
}

/// Swaps the first and third byte of every pixel (RGB <-> BGR, RGBA <-> BGRA).
fn swap_rb(px: &[u8], channels: usize) -> Vec<u8> {
    let mut v = px.to_vec();
    for p in v.chunks_exact_mut(channels) {
        p.swap(0, 2);
    }
    v
}

const SIZES: &[(usize, usize)] = &[(1, 1), (1, 7), (7, 1), (16, 16), (17, 33), (64, 48), (129, 65)];

// ---- simple API ----

#[test]
fn lossless_roundtrip_is_exact() {
    for &(w, h) in SIZES {
        let (wi, hi) = (w as i32, h as i32);
        let rgb = image(w, h, 3, 1);
        let rgba = image(w, h, 4, 2);

        let webp = webp_encode_lossless_rgb(&rgb, wi, hi, wi * 3).expect("encode rgb");
        assert_eq!(webp_get_info(&webp), Some((wi, hi)), "{w}x{h}");
        let d = decode_rgb(&webp).expect("decode rgb");
        assert_eq!((d.width, d.height, d.stride), (wi, hi, wi * 3));
        assert_eq!(d.data, rgb, "rgb {w}x{h}");
        assert_eq!(decode_bgr(&webp).unwrap().data, swap_rb(&rgb, 3), "bgr view of rgb {w}x{h}");

        let webp = webp_encode_lossless_rgba(&rgba, wi, hi, wi * 4).expect("encode rgba");
        assert_eq!(decode_rgba(&webp).unwrap().data, rgba, "rgba {w}x{h}");
        assert_eq!(decode_bgra(&webp).unwrap().data, swap_rb(&rgba, 4), "bgra view of rgba {w}x{h}");
        let argb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
        assert_eq!(decode_argb(&webp).unwrap().data, argb, "argb view of rgba {w}x{h}");

        let webp = webp_encode_lossless_bgr(&swap_rb(&rgb, 3), wi, hi, wi * 3).expect("encode bgr");
        assert_eq!(decode_rgb(&webp).unwrap().data, rgb, "bgr input {w}x{h}");
        let webp = webp_encode_lossless_bgra(&swap_rb(&rgba, 4), wi, hi, wi * 4).expect("encode bgra");
        assert_eq!(decode_rgba(&webp).unwrap().data, rgba, "bgra input {w}x{h}");
    }
}

#[test]
fn lossy_roundtrip_is_close_and_improves_with_quality() {
    let (w, h) = (96usize, 72usize);
    let (wi, hi) = (w as i32, h as i32);
    let rgb = image(w, h, 3, 3);

    let mut last_psnr = 0.0;
    let mut last_size = 0;
    for quality in [10.0f32, 50.0, 90.0] {
        let webp = webp_encode_rgb(&rgb, wi, hi, wi * 3, quality).expect("encode");
        let d = decode_rgb(&webp).expect("decode");
        assert_eq!((d.width, d.height), (wi, hi));
        let p = psnr(&d.data, &rgb);
        assert!(p > 24.0, "quality {quality}: PSNR {p:.2} dB is too low");
        assert!(p > last_psnr, "quality {quality}: PSNR {p:.2} did not improve on {last_psnr:.2}");
        assert!(webp.len() > last_size, "quality {quality}: {} bytes, not larger than {last_size}", webp.len());
        last_psnr = p;
        last_size = webp.len();
    }
    assert!(last_psnr > 34.0, "quality 90 PSNR {last_psnr:.2} dB is too low");

    // The BGR entry point describes the same picture.
    let from_bgr = webp_encode_bgr(&swap_rb(&rgb, 3), wi, hi, wi * 3, 50.0).unwrap();
    assert_eq!(from_bgr, webp_encode_rgb(&rgb, wi, hi, wi * 3, 50.0).unwrap());
}

#[test]
fn lossy_alpha_is_kept() {
    let (w, h) = (64usize, 40usize);
    let (wi, hi) = (w as i32, h as i32);
    let rgba = image(w, h, 4, 4);
    let webp = webp_encode_rgba(&rgba, wi, hi, wi * 4, 80.0).expect("encode");

    let mut f = WebPBitstreamFeatures::default();
    assert_eq!(webp_get_features(&webp, &mut f), VP8StatusCode::Ok);
    assert_eq!((f.width, f.height, f.has_alpha, f.has_animation, f.format), (wi, hi, 1, 0, 1));

    // Alpha is stored losslessly at the default alpha_quality of 100.
    let d = decode_rgba(&webp).expect("decode");
    let alpha_in: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    let alpha_out: Vec<u8> = d.data.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    assert_eq!(alpha_out, alpha_in);

    assert_eq!(
        webp_encode_bgra(&swap_rb(&rgba, 4), wi, hi, wi * 4, 80.0).unwrap(),
        webp,
        "BGRA entry point"
    );
    // An RGB encode of the same size has no alpha.
    let opaque = webp_encode_rgb(&image(w, h, 3, 4), wi, hi, wi * 3, 80.0).unwrap();
    assert_eq!(webp_get_features(&opaque, &mut f), VP8StatusCode::Ok);
    assert_eq!(f.has_alpha, 0);
}

#[test]
fn row_stride_larger_than_the_row_is_honoured() {
    let (w, h) = (13usize, 9usize);
    let tight = image(w, h, 3, 5);
    let stride = w * 3 + 5;
    let mut padded = vec![0xAAu8; stride * h];
    for y in 0..h {
        padded[y * stride..y * stride + w * 3].copy_from_slice(&tight[y * w * 3..(y + 1) * w * 3]);
    }
    let a = webp_encode_lossless_rgb(&tight, w as i32, h as i32, (w * 3) as i32).unwrap();
    let b = webp_encode_lossless_rgb(&padded, w as i32, h as i32, stride as i32).unwrap();
    assert_eq!(a, b, "padding bytes must not reach the bitstream");

    // Decoding into a caller buffer with a wider stride leaves the padding alone.
    let mut out = vec![0x55u8; stride * h];
    assert!(decode_rgb_into(&a, &mut out, stride as i32));
    for y in 0..h {
        assert_eq!(&out[y * stride..y * stride + w * 3], &tight[y * w * 3..(y + 1) * w * 3], "row {y}");
        if y + 1 < h {
            assert!(out[y * stride + w * 3..(y + 1) * stride].iter().all(|&b| b == 0x55), "padding of row {y}");
        }
    }
}

#[test]
fn decode_yuv_has_the_420_layout() {
    let (w, h) = (33usize, 17usize); // odd sizes: chroma is rounded up
    let webp = webp_encode_rgb(&image(w, h, 3, 6), w as i32, h as i32, (w * 3) as i32, 75.0).unwrap();
    let yuv = decode_yuv(&webp).expect("decode");
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    assert_eq!((yuv.width, yuv.height), (w as i32, h as i32));
    assert!(yuv.stride as usize >= w && yuv.uv_stride as usize >= cw);
    assert!(yuv.y.len() >= yuv.stride as usize * (h - 1) + w);
    assert!(yuv.u.len() >= yuv.uv_stride as usize * (ch - 1) + cw);
    assert_eq!(yuv.u.len(), yuv.v.len());
}

// ---- bad input ----

#[test]
fn bad_input_is_rejected_not_panicked_on() {
    let (w, h) = (40usize, 30usize);
    let lossy = webp_encode_rgba(&image(w, h, 4, 7), w as i32, h as i32, (w * 4) as i32, 60.0).unwrap();
    let lossless = webp_encode_lossless_rgba(&image(w, h, 4, 7), w as i32, h as i32, (w * 4) as i32).unwrap();

    for junk in [&b""[..], b"RIFF", b"not a webp file at all, just text", &[0u8; 64], &[0xFFu8; 64]] {
        assert_eq!(webp_get_info(junk), None);
        assert!(decode_rgba(junk).is_none());
        assert!(webp_demux(junk).is_none());
    }

    for (name, file) in [("lossy", &lossy), ("lossless", &lossless)] {
        assert!(decode_rgba(file).is_some(), "{name}: the intact file decodes");
        // Every proper prefix must fail cleanly.
        for len in 0..file.len() {
            assert!(decode_rgba(&file[..len]).is_none(), "{name}: prefix of {len} bytes decoded");
        }
        // Single-byte corruption anywhere may decode or fail, but must not panic, and a decode that succeeds
        // must still have the size the header announces.
        for i in 0..file.len() {
            let mut bad = file.to_vec();
            bad[i] ^= 0x5A;
            if let (Some(d), Some((bw, bh))) = (decode_rgba(&bad), webp_get_info(&bad)) {
                assert_eq!((d.width, d.height), (bw, bh), "{name}: byte {i}");
                assert_eq!(d.data.len(), (bw * bh * 4) as usize, "{name}: byte {i}");
            }
        }
    }

    // A caller buffer that is too small is refused and left alone.
    let mut small = vec![0x33u8; w * h * 4 - 1];
    assert!(!decode_rgba_into(&lossy, &mut small, (w * 4) as i32));
    assert!(small.iter().all(|&b| b == 0x33));
}

#[test]
fn encoder_rejects_bad_parameters() {
    let px = image(8, 8, 3, 8);
    assert!(webp_encode_rgb(&px, 0, 8, 24, 75.0).is_none(), "zero width");
    assert!(webp_encode_rgb(&px, 8, -1, 24, 75.0).is_none(), "negative height");
    assert!(webp_encode_rgb(&px, 16384, 1, 16384 * 3, 75.0).is_none(), "wider than WEBP_MAX_DIMENSION");
    assert!(webp_encode_rgb(&px, 8, 8, 24, 101.0).is_none(), "quality above 100");
    assert!(webp_encode_rgb(&px, 8, 8, 24, -1.0).is_none(), "negative quality");

    let mut config = WebPConfig::default();
    assert!(webp_validate_config(&config));
    config.method = 7;
    assert!(!webp_validate_config(&config), "method above 6");
    assert!(!webp_config_lossless_preset(&mut WebPConfig::default(), 10), "lossless level above 9");

    // An invalid configuration is reported through the picture's error code.
    let mut pic = webp_picture_init();
    pic.width = 8;
    pic.height = 8;
    assert!(webp_picture_import_rgba(&mut pic, &image(8, 8, 4, 8), 32));
    assert!(!webp_encode(&config, &mut pic));
    assert_eq!(pic.error_code, EncodingError::InvalidConfiguration);
}

// ---- advanced API ----

fn picture_from_rgba(rgba: &[u8], w: usize, h: usize, use_argb: bool) -> WebPPicture {
    let mut pic = webp_picture_init();
    pic.use_argb = use_argb as i32;
    pic.width = w as i32;
    pic.height = h as i32;
    assert!(webp_picture_import_rgba(&mut pic, rgba, (w * 4) as i32));
    pic
}

fn encode_picture(config: &WebPConfig, pic: &mut WebPPicture) -> Vec<u8> {
    let writer = pic.set_memory_writer();
    assert!(webp_encode(config, pic), "encode failed: {:?}", pic.error_code);
    let bytes = writer.borrow().bytes().to_vec();
    bytes
}

#[test]
fn advanced_encode_matches_simple_encode_and_reports_stats() {
    let (w, h) = (48usize, 32usize);
    let rgba = image(w, h, 4, 9);

    let mut config = WebPConfig::zeroed();
    assert!(webp_config_preset(&mut config, Preset::Default, 75.0));
    let mut pic = picture_from_rgba(&rgba, w, h, false);
    pic.stats = Some(Default::default());
    let mut progress = Vec::new();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen2 = std::rc::Rc::clone(&seen);
    pic.progress_hook = Some(std::rc::Rc::new(std::cell::RefCell::new(move |percent: i32| {
        seen2.borrow_mut().push(percent);
        true
    })));
    let bytes = encode_picture(&config, &mut pic);
    progress.extend(seen.borrow().iter().copied());

    assert_eq!(bytes, webp_encode_rgba(&rgba, w as i32, h as i32, (w * 4) as i32, 75.0).unwrap());
    let stats = pic.stats.expect("stats were requested");
    assert_eq!(stats.coded_size as usize, bytes.len());
    assert_eq!(progress.last(), Some(&100));
    assert!(progress.windows(2).all(|p| p[0] <= p[1]), "progress goes forward: {progress:?}");

    // Returning false from the progress hook aborts the encode.
    let mut pic = picture_from_rgba(&rgba, w, h, false);
    pic.progress_hook = Some(std::rc::Rc::new(std::cell::RefCell::new(|_: i32| false)));
    let _writer = pic.set_memory_writer();
    assert!(!webp_encode(&config, &mut pic));
    assert_eq!(pic.error_code, EncodingError::UserAbort);
}

#[test]
fn lossless_presets_all_roundtrip() {
    let (w, h) = (40usize, 24usize);
    let rgba = image(w, h, 4, 10);
    for level in 0..=9 {
        let mut config = WebPConfig::default();
        assert!(webp_config_lossless_preset(&mut config, level));
        config.exact = 1; // keep RGB under fully transparent pixels
        let bytes = encode_picture(&config, &mut picture_from_rgba(&rgba, w, h, true));
        assert_eq!(decode_rgba(&bytes).expect("decode").data, rgba, "level {level}");
    }
}

#[test]
fn picture_crop_and_rescale_change_the_encoded_size() {
    let (w, h) = (64usize, 48usize);
    let rgba = image(w, h, 4, 11);
    let config = WebPConfig { lossless: 1, exact: 1, ..Default::default() };

    let mut pic = picture_from_rgba(&rgba, w, h, true);
    assert!(webp_picture_crop(&mut pic, 8, 4, 20, 10));
    let cropped = decode_rgba(&encode_picture(&config, &mut pic)).unwrap();
    assert_eq!((cropped.width, cropped.height), (20, 10));
    for y in 0..10 {
        let src = &rgba[((y + 4) * w + 8) * 4..((y + 4) * w + 28) * 4];
        assert_eq!(&cropped.data[y * 80..(y + 1) * 80], src, "cropped row {y}");
    }
    assert!(!webp_picture_crop(&mut pic, 0, 0, 21, 10), "a crop outside the picture is refused");

    let mut pic = picture_from_rgba(&rgba, w, h, true);
    assert!(webp_picture_rescale(&mut pic, 32, 0), "height 0 keeps the aspect ratio");
    assert_eq!((pic.width, pic.height), (32, 24));
    let scaled = decode_rgba(&encode_picture(&config, &mut pic)).unwrap();
    assert_eq!((scaled.width, scaled.height), (32, 24));
}

#[test]
fn advanced_decode_crop_scale_flip() {
    let (w, h) = (60usize, 40usize);
    let rgba = image(w, h, 4, 12);
    let webp = webp_encode_lossless_rgba(&rgba, w as i32, h as i32, (w * 4) as i32).unwrap();
    let row = |data: &[u8], stride: usize, y: usize, n: usize| data[y * stride..y * stride + n * 4].to_vec();

    let decode = |setup: &dyn Fn(&mut WebPDecoderConfig)| {
        let mut config = WebPDecoderConfig::default();
        assert!(webp_init_decoder_config(&mut config));
        config.output.colorspace = MODE_RGBA;
        setup(&mut config);
        assert_eq!(webp_decode(&webp, &mut config), VP8StatusCode::Ok);
        config
    };

    // Crop: lossless, so the cropped pixels are the source pixels.
    let c = decode(&|c| {
        c.options.use_cropping = 1;
        c.options.crop_left = 10;
        c.options.crop_top = 6;
        c.options.crop_width = 24;
        c.options.crop_height = 12;
    });
    assert_eq!((c.output.width, c.output.height), (24, 12));
    assert_eq!((c.input.width, c.input.height, c.input.has_alpha), (w as i32, h as i32, 1));
    let stride = c.output.rgba.stride as usize;
    for y in 0..12 {
        let src = &rgba[((y + 6) * w + 10) * 4..((y + 6) * w + 34) * 4];
        assert_eq!(row(&c.output.rgba.rgba, stride, y, 24), src, "cropped row {y}");
    }

    // Flip: rows come out bottom-up.
    let c = decode(&|c| c.options.flip = 1);
    assert_eq!((c.output.width, c.output.height), (w as i32, h as i32));
    let stride = c.output.rgba.stride as usize;
    for y in 0..h {
        let src = &rgba[(h - 1 - y) * w * 4..(h - y) * w * 4];
        assert_eq!(row(&c.output.rgba.rgba, stride, y, w), src, "flipped row {y}");
    }

    // Scale: the output has the requested size; BGRA output is selectable.
    let c = decode(&|c| {
        c.output.colorspace = MODE_BGRA;
        c.options.use_scaling = 1;
        c.options.scaled_width = 30;
        c.options.scaled_height = 20;
    });
    assert_eq!((c.output.width, c.output.height), (30, 20));
    assert!(c.output.rgba.rgba.len() >= 30 * 20 * 4);

    // A crop outside the picture is an invalid parameter.
    let mut bad = WebPDecoderConfig::default();
    assert!(webp_init_decoder_config(&mut bad));
    bad.options.use_cropping = 1;
    bad.options.crop_left = 50;
    bad.options.crop_width = 20;
    bad.options.crop_height = 10;
    assert_eq!(webp_decode(&webp, &mut bad), VP8StatusCode::InvalidParam);
}

#[test]
fn threaded_decode_equals_single_threaded() {
    let (w, h) = (160usize, 120usize);
    let webp = webp_encode_rgba(&image(w, h, 4, 13), w as i32, h as i32, (w * 4) as i32, 70.0).unwrap();
    let decode = |threads: i32| {
        let mut config = WebPDecoderConfig::default();
        assert!(webp_init_decoder_config(&mut config));
        config.output.colorspace = MODE_RGBA;
        config.options.use_threads = threads;
        assert_eq!(webp_decode(&webp, &mut config), VP8StatusCode::Ok);
        config.output.rgba.rgba
    };
    assert_eq!(decode(1), decode(0));
    assert_eq!(decode(0), decode_rgba(&webp).unwrap().data);
}

// ---- incremental decoding ----

#[test]
fn incremental_decode_equals_one_shot_for_every_chunking() {
    let (w, h) = (72usize, 56usize);
    let rgba = image(w, h, 4, 14);
    let files = [
        ("lossy", webp_encode_rgba(&rgba, w as i32, h as i32, (w * 4) as i32, 70.0).unwrap()),
        ("lossless", webp_encode_lossless_rgba(&rgba, w as i32, h as i32, (w * 4) as i32).unwrap()),
    ];
    for (name, file) in &files {
        let expected = decode_rgb(file).unwrap();
        for chunk in [1usize, 2, 3, 7, 64, 1000, file.len()] {
            let mut idec = webp_i_new_decoder(None).expect("decoder");
            let mut last_y = 0;
            let mut status = VP8StatusCode::Suspended;
            for (i, part) in file.chunks(chunk).enumerate() {
                let before = status;
                status = idec.append(part);
                // `Suspended` until the picture is complete, then `Ok` for good. `Ok` can come a few bytes
                // before the end of the file: the decoder stops at the last macroblock, not at the last byte.
                assert!(
                    status == VP8StatusCode::Ok || (status == VP8StatusCode::Suspended && before == status),
                    "{name}, chunk {chunk}, part {i}: {before:?} then {status:?}"
                );
                if let Some(view) = idec.dec_get_rgb() {
                    assert!(view.last_y >= last_y, "{name}: rows never go back");
                    assert!(view.last_y <= view.height);
                    last_y = view.last_y;
                }
            }
            assert_eq!(status, VP8StatusCode::Ok, "{name}, chunk {chunk}");
            let view = idec.dec_get_rgb().expect("output");
            assert_eq!((view.width, view.height, view.last_y), (w as i32, h as i32, h as i32));
            let stride = view.stride as usize;
            for y in 0..h {
                let got = &view.rgba[view.offset + y * stride..view.offset + y * stride + w * 3];
                let want = &expected.data[y * expected.stride as usize..][..w * 3];
                assert_eq!(got, want, "{name}, chunk {chunk}, row {y}");
            }
        }
        // Half a file is never a whole picture.
        let mut idec = webp_i_new_decoder(None).unwrap();
        assert_eq!(idec.append(&file[..file.len() / 2]), VP8StatusCode::Suspended, "{name} truncated");
        assert!(idec.dec_get_rgb().is_none_or(|view| view.last_y < h as i32), "{name} truncated");
    }

    let mut idec = webp_i_new_decoder(None).unwrap();
    assert_eq!(idec.append(b"RIFF\x10\0\0\0JUNKjunkjunkjunkjunk"), VP8StatusCode::BitstreamError);
}

// ---- animation ----

/// A `w`x`h` RGBA frame: a solid background with one square that moves with `step`.
fn anim_frame(w: usize, h: usize, step: usize) -> Vec<u8> {
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let inside = (step * 6..step * 6 + 12).contains(&x) && (8..20).contains(&y);
            let c: [u8; 4] = if inside { [250, 40, 40, 255] } else { [20, 60, 140, 255] };
            px[(y * w + x) * 4..][..4].copy_from_slice(&c);
        }
    }
    px
}

fn encode_animation(w: usize, h: usize, frames: usize, duration_ms: i32, loop_count: i32) -> Vec<u8> {
    let mut options = WebPAnimEncoderOptions::default();
    assert!(webp_anim_encoder_options_init(Some(&mut options)));
    options.anim_params.loop_count = loop_count;
    let mut enc = webp_anim_encoder_new(w as i32, h as i32, Some(&options)).expect("encoder");
    let config = WebPConfig { lossless: 1, ..Default::default() };
    for i in 0..frames {
        let mut pic = picture_from_rgba(&anim_frame(w, h, i), w, h, true);
        assert!(enc.add(Some(&mut pic), i as i32 * duration_ms, Some(&config)), "{}", enc.get_error());
    }
    // The flush call carries the end timestamp, which fixes the duration of the last frame.
    assert!(enc.add(None, frames as i32 * duration_ms, None), "{}", enc.get_error());
    let mut out = WebPData::default();
    assert!(enc.assemble(&mut out), "{}", enc.get_error());
    out.as_slice().to_vec()
}

#[test]
fn animation_encode_then_decode_returns_the_frames() {
    let (w, h, n, dur) = (48usize, 32usize, 5usize, 80);
    let file = encode_animation(w, h, n, dur, 3);

    let mut f = WebPBitstreamFeatures::default();
    assert_eq!(webp_get_features(&file, &mut f), VP8StatusCode::Ok);
    assert_eq!((f.width, f.height, f.has_animation), (w as i32, h as i32, 1));
    // The still-image decoder does not decode animations.
    assert!(decode_rgba(&file).is_none());

    let mut dec = webp_anim_decoder_new(&file, None).expect("anim decoder");
    let info = webp_anim_decoder_get_info(&dec);
    assert_eq!(
        (info.canvas_width, info.canvas_height, info.frame_count, info.loop_count),
        (w as u32, h as u32, n as u32, 3)
    );
    for pass in 0..2 {
        for i in 0..n {
            assert!(webp_anim_decoder_has_more_frames(&dec));
            let (canvas, timestamp) = webp_anim_decoder_get_next(&mut dec).expect("frame");
            assert_eq!(timestamp, (i as i32 + 1) * dur, "pass {pass}: end time of frame {i}");
            assert_eq!(canvas, &anim_frame(w, h, i)[..], "pass {pass}: canvas of frame {i}");
        }
        assert!(!webp_anim_decoder_has_more_frames(&dec));
        assert!(webp_anim_decoder_get_next(&mut dec).is_none());
        webp_anim_decoder_reset(&mut dec);
    }
}

#[test]
fn demux_lists_the_frames_of_an_animation() {
    let (w, h, n, dur) = (48usize, 32usize, 4usize, 50);
    let file = encode_animation(w, h, n, dur, 0);
    let dmux = webp_demux(&file).expect("demux");
    assert_eq!(webp_demux_get_i(&dmux, FormatFeature::CanvasWidth), w as u32);
    assert_eq!(webp_demux_get_i(&dmux, FormatFeature::CanvasHeight), h as u32);
    assert_eq!(webp_demux_get_i(&dmux, FormatFeature::FrameCount), n as u32);
    assert_eq!(webp_demux_get_i(&dmux, FormatFeature::LoopCount), 0);
    assert_ne!(webp_demux_get_i(&dmux, FormatFeature::FormatFlags) & ANIMATION_FLAG, 0);

    let mut iter = WebPIterator::default();
    assert!(webp_demux_get_frame(&dmux, 1, &mut iter));
    let mut count = 0;
    loop {
        count += 1;
        assert_eq!((iter.frame_num, iter.num_frames), (count, n as i32));
        assert_eq!(iter.duration, dur);
        assert_eq!(iter.complete, 1);
        // Frames after the first cover only what changed, and each one is a still image of its own.
        assert!(iter.x_offset + iter.width <= w as i32 && iter.y_offset + iter.height <= h as i32);
        let sub = decode_rgba(iter.fragment).expect("frame bitstream decodes on its own");
        assert_eq!((sub.width, sub.height), (iter.width, iter.height));
        if !webp_demux_next_frame(&mut iter) {
            break;
        }
    }
    assert_eq!(count, n as i32);
    assert!(webp_demux_get_frame(&dmux, 0, &mut iter), "frame 0 is the last frame");
    assert_eq!(iter.frame_num, n as i32);
    assert!(!webp_demux_get_frame(&dmux, n as i32 + 1, &mut iter));
}

// ---- metadata ----

#[test]
fn mux_metadata_roundtrip() {
    let (w, h) = (24usize, 16usize);
    let rgba = image(w, h, 4, 15);
    let plain = webp_encode_lossless_rgba(&rgba, w as i32, h as i32, (w * 4) as i32).unwrap();
    let exif = b"Exif\0\0fake exif payload".to_vec();
    let icc = vec![7u8; 131]; // odd length: the chunk is padded in the file

    let mut mux = webp_mux_create(&WebPData::new(plain.clone()), true).expect("mux");
    assert_eq!(webp_mux_set_chunk(&mut mux, b"EXIF", &WebPData::new(exif.clone()), true), WebPMuxError::Ok);
    assert_eq!(webp_mux_set_chunk(&mut mux, b"ICCP", &WebPData::new(icc.clone()), true), WebPMuxError::Ok);
    let mut out = WebPData::default();
    assert_eq!(webp_mux_assemble(&mut mux, &mut out), WebPMuxError::Ok);
    let tagged = out.as_slice().to_vec();
    assert!(tagged.len() > plain.len() + exif.len() + icc.len());

    // The pixels are untouched.
    assert_eq!(decode_rgba(&tagged).unwrap().data, rgba);

    // Read back through mux ...
    let mux2 = webp_mux_create(&WebPData::new(tagged.clone()), true).expect("mux of tagged file");
    let mut flags = 0;
    assert_eq!(webp_mux_get_features(&mux2, &mut flags), WebPMuxError::Ok);
    assert_eq!(flags & (EXIF_FLAG | ICCP_FLAG | ALPHA_FLAG), EXIF_FLAG | ICCP_FLAG | ALPHA_FLAG);
    let mut chunk = WebPData::default();
    assert_eq!(webp_mux_get_chunk(&mux2, b"EXIF", &mut chunk), WebPMuxError::Ok);
    assert_eq!(chunk.as_slice(), &exif[..]);
    assert_eq!(webp_mux_get_chunk(&mux2, b"ICCP", &mut chunk), WebPMuxError::Ok);
    assert_eq!(chunk.as_slice(), &icc[..]);
    assert_eq!(webp_mux_get_chunk(&mux2, b"XMP ", &mut chunk), WebPMuxError::NotFound);

    // ... and through demux, which borrows the file instead of copying it.
    let dmux = webp_demux(&tagged).expect("demux");
    let mut it = WebPChunkIterator::default();
    assert!(webp_demux_get_chunk(&dmux, b"EXIF", 1, &mut it));
    assert_eq!((it.chunk, it.num_chunks), (&exif[..], 1));
    assert!(webp_demux_get_chunk(&dmux, b"ICCP", 1, &mut it));
    assert_eq!(it.chunk, &icc[..]);
    assert!(!webp_demux_get_chunk(&dmux, b"XMP ", 1, &mut it));

    // Removing the chunks gives a file without them.
    let mut mux3 = webp_mux_create(&WebPData::new(tagged), true).unwrap();
    assert_eq!(webp_mux_delete_chunk(&mut mux3, b"EXIF"), WebPMuxError::Ok);
    assert_eq!(webp_mux_delete_chunk(&mut mux3, b"ICCP"), WebPMuxError::Ok);
    assert_eq!(webp_mux_delete_chunk(&mut mux3, b"EXIF"), WebPMuxError::NotFound);
    let mut stripped = WebPData::default();
    assert_eq!(webp_mux_assemble(&mut mux3, &mut stripped), WebPMuxError::Ok);
    let mux4 = webp_mux_create(&stripped, true).unwrap();
    assert_eq!(webp_mux_get_features(&mux4, &mut flags), WebPMuxError::Ok);
    assert_eq!(flags & (EXIF_FLAG | ICCP_FLAG), 0);
    assert_eq!(decode_rgba(stripped.as_slice()).unwrap().data, rgba);
}
