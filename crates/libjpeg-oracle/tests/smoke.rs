use libjpeg_oracle::*;

fn rgb_stream(w: u32, h: u32, tweak: impl FnOnce(&mut CompressParams)) -> Vec<u8> {
    let mut p = CompressParams::new8(w, h, 3, jcs::RGB, synth_image(w, h, 3, 7, SynthKind::Photo));
    p.quality = Some(90);
    tweak(&mut p);
    compress(&p).expect("compress")
}

#[test]
fn compress_then_decode_420() {
    let jpg = rgb_stream(33, 17, |_| {});
    assert_eq!(&jpg[..2], &[0xFF, 0xD8]);
    let r = decode(&jpg, &DecodeOptions::default());
    assert!(r.ok, "{} (code {})", r.error_message, r.error_code);
    assert_eq!(r.stage, 4);
    assert_eq!((r.image_width, r.image_height), (33, 17));
    assert_eq!(
        (r.output_width, r.output_height, r.output_components),
        (33, 17, 3)
    );
    assert_eq!(r.pixels.len(), 33 * 17 * 3);
    assert_eq!(r.rows_read, 17);
    assert_eq!(r.jpeg_color_space, jcs::YCBCR);
    assert_eq!(r.data_precision, 8);
    assert!(r.saw_jfif_marker && !r.progressive_mode && !r.arith_code && !r.lossless);
    let samp: Vec<(i32, i32)> = r
        .components
        .iter()
        .map(|c| (c.h_samp_factor, c.v_samp_factor))
        .collect();
    assert_eq!(samp, vec![(2, 2), (1, 1), (1, 1)]);
    assert!(r.quant_tables[0].is_some() && r.quant_tables[1].is_some());
    assert!(r.dc_huff_tables[0].is_some() && r.ac_huff_tables[1].is_some());
    assert_eq!(r.bytes_consumed, jpg.len());
    assert_eq!(r.num_warnings, 0);
    // the jpegdec.c convenience configuration gives the same pixels
    let j = decode_jpegdec_like(&jpg);
    assert!(j.ok);
    assert_eq!(j.pixels, r.pixels);
    // several rows per call do not change the output
    let r4 = decode(
        &jpg,
        &DecodeOptions {
            rows_per_call: 5,
            ..DecodeOptions::default()
        },
    );
    assert_eq!(r4.pixels, r.pixels);
}

#[test]
fn decode_options_and_scaling() {
    let jpg = rgb_stream(33, 17, |_| {});
    let base = decode(&jpg, &DecodeOptions::default());
    for (m, name) in [(dct::IFAST, "ifast"), (dct::FLOAT, "float")] {
        let r = decode(
            &jpg,
            &DecodeOptions {
                dct_method: m,
                ..DecodeOptions::default()
            },
        );
        assert!(r.ok, "{}", name);
        assert_eq!(r.pixels.len(), base.pixels.len());
        let max_diff = r
            .pixels
            .iter()
            .zip(&base.pixels)
            .map(|(&a, &b)| (a as i32 - b as i32).abs())
            .max()
            .unwrap();
        assert!(max_diff <= 8, "{} differs from islow by {}", name, max_diff);
    }
    let nofancy = decode(
        &jpg,
        &DecodeOptions {
            do_fancy_upsampling: false,
            ..DecodeOptions::default()
        },
    );
    assert!(nofancy.ok);
    assert_ne!(
        nofancy.pixels, base.pixels,
        "fancy upsampling should matter for 4:2:0 photo-like input"
    );
    for (denom, ow, oh) in [(2u32, 17u32, 9u32), (4, 9, 5), (8, 5, 3)] {
        let r = decode(
            &jpg,
            &DecodeOptions {
                scale_num: 1,
                scale_denom: denom,
                ..DecodeOptions::default()
            },
        );
        assert!(r.ok, "1/{}", denom);
        assert_eq!((r.output_width, r.output_height), (ow, oh), "1/{}", denom);
        assert_eq!(r.pixels.len(), (ow * oh * 3) as usize);
        assert_eq!((r.scale_num, r.scale_denom), (1, denom));
        assert_eq!(r.components[0].dct_scaled_size, (8 / denom) as i32);
    }
    // grayscale output of a colour stream, stop after the header, early stop
    let g = decode(
        &jpg,
        &DecodeOptions {
            out_color_space: jcs::GRAYSCALE,
            ..DecodeOptions::default()
        },
    );
    assert!(g.ok && g.output_components == 1 && g.pixels.len() == 33 * 17);
    let hdr = decode(
        &jpg,
        &DecodeOptions {
            stop_after_header: true,
            ..DecodeOptions::default()
        },
    );
    assert!(hdr.ok && hdr.header_done && !hdr.start_done && hdr.pixels.is_empty());
    assert_eq!((hdr.image_width, hdr.image_height), (33, 17));
    let part = decode(
        &jpg,
        &DecodeOptions {
            max_rows: Some(5),
            ..DecodeOptions::default()
        },
    );
    assert!(part.ok && part.aborted && part.rows_read == 5 && part.pixels.len() == 5 * 33 * 3);
    assert_eq!(part.pixels[..], base.pixels[..5 * 33 * 3]);
    let fin = decode(
        &jpg,
        &DecodeOptions {
            max_rows: Some(5),
            early_stop: EarlyStop::Finish,
            ..DecodeOptions::default()
        },
    );
    assert!(!fin.ok);
    assert_eq!(fin.error_code, codes::JERR_TOO_LITTLE_DATA);
    // 1/8 scaling needs no more than one row per call to be exact
    assert_eq!(
        codes::MESSAGE_NAMES[codes::JERR_FILE_READ as usize],
        "JERR_FILE_READ"
    );
}

#[test]
fn truncated_stream_eof_modes() {
    let jpg = rgb_stream(64, 48, |p| p.quality = Some(95));
    let cut = &jpg[..jpg.len() * 6 / 10];
    let strict = decode(cut, &DecodeOptions::default());
    assert!(!strict.ok);
    assert_eq!(strict.error_code, codes::JERR_FILE_READ);
    assert_eq!(strict.stage, 2, "the error happens while reading scanlines");
    assert!(
        strict.error_message.contains("Input file read error"),
        "{}",
        strict.error_message
    );
    assert!(strict.rows_read < 48);
    let lenient = decode(
        cut,
        &DecodeOptions {
            eof_mode: EofMode::FakeEoi,
            ..DecodeOptions::default()
        },
    );
    assert!(lenient.ok, "{}", lenient.error_message);
    assert!(lenient.fake_eoi_inserted);
    assert!(lenient
        .warnings
        .iter()
        .any(|w| w.code == codes::JWRN_JPEG_EOF));
    assert!(lenient.num_warnings >= 1);
    assert_eq!(lenient.rows_read, 48);
    // truncated inside the headers
    let hdr_cut = decode(&jpg[..30], &DecodeOptions::default());
    assert!(!hdr_cut.ok && hdr_cut.stage == 0 && hdr_cut.error_code == codes::JERR_FILE_READ);
    // not a JPEG at all
    let bad = decode_jpegdec_like(b"hello world");
    assert!(!bad.ok && bad.precheck_failed);
    let bad2 = decode(b"\xFF\xD8hello world", &DecodeOptions::default());
    assert!(!bad2.ok && bad2.error_code != 0);
    let empty = decode(
        &[],
        &DecodeOptions {
            eof_mode: EofMode::FakeEoi,
            ..DecodeOptions::default()
        },
    );
    assert!(!empty.ok && empty.error_code == codes::JERR_INPUT_EMPTY);
}

#[test]
fn twelve_bit_and_lossless() {
    // 12-bit lossy, three components
    let px = synth_image16(31, 19, 3, 3, SynthKind::Photo, 12);
    let mut p = CompressParams::new16(31, 19, 12, 3, jcs::RGB, px);
    p.quality = Some(90);
    let jpg = compress(&p).expect("12-bit compress");
    let r = decode(&jpg, &DecodeOptions::default());
    assert!(r.ok, "{}", r.error_message);
    assert_eq!(r.data_precision, 12);
    assert_eq!(r.read_api_used, 12);
    assert_eq!(r.sample_size, 2);
    assert_eq!(r.pixels16.len(), 31 * 19 * 3);
    assert!(r.pixels16.iter().all(|&v| v < 4096));
    assert!(!r.lossless);
    // the jpegdec.c entry point (8-bit read_scanlines) refuses it
    let j = decode_jpegdec_like(&jpg);
    assert!(!j.ok);
    assert_eq!(j.error_code, codes::JERR_BAD_PRECISION);

    // lossless 8-bit RGB: exact round trip
    let px8 = synth_image(23, 11, 3, 5, SynthKind::Photo);
    let mut p = CompressParams::new8(23, 11, 3, jcs::RGB, px8.clone());
    p.jpeg_color_space = Some(jcs::RGB);
    p.lossless = Some((1, 0));
    let jpg = compress(&p).expect("lossless 8");
    let r = decode(&jpg, &DecodeOptions::default());
    assert!(r.ok, "{}", r.error_message);
    assert!(r.lossless && r.data_precision == 8);
    assert_eq!(r.pixels, px8);

    // lossless 16-bit grayscale, predictor 4, exact round trip
    let px16 = synth_image16(19, 13, 1, 9, SynthKind::Noise, 16);
    let mut p = CompressParams::new16(19, 13, 16, 1, jcs::GRAYSCALE, px16.clone());
    p.lossless = Some((4, 0));
    let jpg = compress(&p).expect("lossless 16");
    let r = decode(
        &jpg,
        &DecodeOptions {
            out_color_space: jcs::GRAYSCALE,
            ..DecodeOptions::default()
        },
    );
    assert!(r.ok, "{}", r.error_message);
    assert!(r.lossless);
    assert_eq!(
        (r.data_precision, r.read_api_used, r.sample_size),
        (16, 16, 2)
    );
    assert_eq!(r.pixels16, px16);

    // bad parameters come back as errors, not crashes
    let mut p = CompressParams::new8(8, 8, 3, jcs::RGB, vec![0; 8 * 8 * 3]);
    p.lossless = Some((9, 0));
    assert!(compress(&p).is_err());
}

#[test]
fn markers_round_trip() {
    let exif: Vec<u8> = b"Exif\0\0MM\0*\0\0\0\x08\0\0".to_vec();
    let icc: Vec<u8> = (0..150_000u32).map(|i| (i * 31 % 251) as u8).collect(); // spans three APP2 segments
    let jpg = rgb_stream(40, 24, |p| {
        p.markers = vec![(MARKER_APP1, exif.clone())];
        p.icc_profile = Some(icc.clone());
        p.comment = Some(b"hello".to_vec());
    });
    let r = decode(
        &jpg,
        &DecodeOptions {
            read_icc: true,
            ..DecodeOptions::default()
        },
    );
    assert!(r.ok, "{}", r.error_message);
    let app1: Vec<&Vec<u8>> = r
        .markers
        .iter()
        .filter(|m| m.0 == MARKER_APP1)
        .map(|m| &m.1)
        .collect();
    assert_eq!(app1, vec![&exif]);
    let app2 = r.markers.iter().filter(|m| m.0 == MARKER_APP2).count();
    assert_eq!(app2, 3);
    assert!(
        r.markers.iter().all(|m| m.0 != MARKER_COM),
        "COM is not saved by default"
    );
    assert!(r.icc_attempted);
    assert_eq!(r.icc_profile.as_deref(), Some(&icc[..]));
    // saving COM and APP0 too
    let r = decode(
        &jpg,
        &DecodeOptions {
            save_markers: vec![(MARKER_COM, 0xffff), (MARKER_APP0, 0xffff)],
            ..DecodeOptions::default()
        },
    );
    let kinds: Vec<u8> = r.markers.iter().map(|m| m.0).collect();
    assert!(
        kinds.contains(&MARKER_COM) && kinds.contains(&MARKER_APP0),
        "{:?}",
        kinds
    );
    let com = r.markers.iter().find(|m| m.0 == MARKER_COM).unwrap();
    assert_eq!(com.1, b"hello");
    // a limit shorter than the marker truncates the saved data and keeps the original length
    let r = decode(
        &jpg,
        &DecodeOptions {
            save_markers: vec![(MARKER_APP1, 4)],
            ..DecodeOptions::default()
        },
    );
    assert_eq!(r.markers.len(), 1);
    assert_eq!(r.markers[0].1, &exif[..4]);
    assert_eq!(r.marker_original_lengths[0] as usize, exif.len());
}

#[test]
fn coding_mode_combinations() {
    for (progressive, arith, optimize) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (false, false, true),
    ] {
        let jpg = rgb_stream(50, 37, |p| {
            p.progressive = progressive;
            p.arith_code = arith;
            p.optimize_coding = optimize;
            p.restart_interval = 3;
            p.sampling = Some(vec![(2, 1), (1, 1), (1, 1)]);
        });
        let r = decode(&jpg, &DecodeOptions::default());
        assert!(
            r.ok,
            "prog={} arith={} opt={}: {}",
            progressive, arith, optimize, r.error_message
        );
        assert_eq!((r.progressive_mode, r.arith_code), (progressive, arith));
        assert_eq!(r.restart_interval, 3);
        assert_eq!(r.pixels.len(), 50 * 37 * 3);
        if progressive {
            assert!(r.input_scan_number > 1);
        }
        assert_eq!(r.num_warnings, 0);
    }
    // a custom scan script
    let script = vec![
        ScanInfo {
            comps: vec![0, 1, 2],
            ss: 0,
            se: 0,
            ah: 0,
            al: 0,
        },
        ScanInfo {
            comps: vec![0],
            ss: 1,
            se: 63,
            ah: 0,
            al: 0,
        },
        ScanInfo {
            comps: vec![1],
            ss: 1,
            se: 63,
            ah: 0,
            al: 0,
        },
        ScanInfo {
            comps: vec![2],
            ss: 1,
            se: 63,
            ah: 0,
            al: 0,
        },
    ];
    let jpg = rgb_stream(20, 20, |p| p.scan_script = Some(script));
    let r = decode(&jpg, &DecodeOptions::default());
    assert!(r.ok, "{}", r.error_message);
    assert!(r.progressive_mode);
    assert_eq!(r.input_scan_number, 4);
}

#[test]
fn synth_is_deterministic() {
    for kind in [
        SynthKind::Gradient,
        SynthKind::Noise,
        SynthKind::Photo,
        SynthKind::Flat,
    ] {
        let a = synth_image(17, 9, 3, 42, kind);
        assert_eq!(a, synth_image(17, 9, 3, 42, kind));
        assert_eq!(a.len(), 17 * 9 * 3);
    }
    assert_ne!(
        synth_image(17, 9, 3, 1, SynthKind::Noise),
        synth_image(17, 9, 3, 2, SynthKind::Noise)
    );
}

#[test]
fn corrupt_input_never_crashes() {
    // Deterministic byte flips / truncations over several stream kinds, in both EOF modes: the driver must come
    // back every time with a consistent result and free everything.
    let streams = vec![
        rgb_stream(40, 31, |_| {}),
        rgb_stream(40, 31, |p| p.progressive = true),
        rgb_stream(40, 31, |p| p.arith_code = true),
        rgb_stream(40, 31, |p| p.restart_interval = 2),
    ];
    let mut seed = 12345u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut ok, mut failed) = (0u32, 0u32);
    for s in &streams {
        for i in 0..150 {
            let mut d = s.clone();
            match i % 3 {
                0 => {
                    for _ in 0..1 + (next() % 4) {
                        let pos = (next() as usize) % d.len();
                        d[pos] ^= 1 << (next() % 8);
                    }
                }
                1 => d.truncate((next() as usize) % d.len()),
                _ => {
                    let pos = (next() as usize) % d.len();
                    d[pos] = next() as u8;
                }
            }
            for mode in [EofMode::ErrorOnEof, EofMode::FakeEoi] {
                let r = decode(
                    &d,
                    &DecodeOptions {
                        eof_mode: mode,
                        read_icc: true,
                        ..DecodeOptions::default()
                    },
                );
                if r.ok {
                    ok += 1;
                    assert_eq!(r.rows_read, r.output_height);
                } else {
                    failed += 1;
                    assert!(
                        r.error_code != 0 || r.zero_read || r.pixel_limit_hit || r.alloc_failed
                    );
                }
            }
        }
    }
    println!(
        "corrupt inputs: {} decoded ok, {} failed cleanly",
        ok, failed
    );
    assert_eq!(ok + failed, 4 * 150 * 2);
}
