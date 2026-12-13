//! Differential tests of enc-vp8l-a: near_lossless_enc.c, predictor_enc.c and vp8l_enc.c against the original C
//! through flat shims (crates/webp-oracle/c/shim_enc_vp8l_a_core.c).
use webp::enc::backward_references::EncProgress;
use webp::enc::config::WebPConfig;
use webp::enc::near_lossless::vp8_apply_near_lossless_raw;
use webp::enc::picture::WebPPicture;
use webp::enc::predictor::{
    vp8l_color_space_transform, vp8l_optimize_sampling, vp8l_residual_image,
};
use webp::enc::vp8l::{vp8l_encode_image, vp8l_encode_stream};
use webp::utils::bit_writer::VP8LBitWriter;
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS};
use webp_oracle as _;

extern "C" {
    fn shim_a_near_lossless(
        argb: *const u32,
        stride: i32,
        w: i32,
        h: i32,
        quality: i32,
        dst: *mut u32,
    ) -> i32;
    fn shim_a_optimize_sampling(
        image: *mut u32,
        fw: i32,
        fh: i32,
        bits: i32,
        max_bits: i32,
        best: *mut i32,
    );
    fn shim_a_residual_image(
        width: i32,
        height: i32,
        min_bits: i32,
        max_bits: i32,
        low_effort: i32,
        argb: *mut u32,
        image: *mut u32,
        near_lossless: i32,
        exact: i32,
        used_subtract_green: i32,
        best_bits: *mut i32,
    ) -> i32;
    fn shim_a_color_space_transform(
        width: i32,
        height: i32,
        bits: i32,
        quality: i32,
        argb: *mut u32,
        image: *mut u32,
        best_bits: *mut i32,
    ) -> i32;
    fn shim_a_encode_image(
        argb: *const u32,
        stride: i32,
        w: i32,
        h: i32,
        p: *const i32,
        out: *mut u8,
        cap: usize,
        err: *mut i32,
        stats: *mut i32,
    ) -> usize;
    fn shim_a_encode_stream(
        argb: *const u32,
        stride: i32,
        w: i32,
        h: i32,
        p: *const i32,
        out: *mut u8,
        cap: usize,
        err: *mut i32,
    ) -> usize;
}

fn to_argb(rgba: &[u8]) -> Vec<u32> {
    rgba.as_chunks::<4>().0.iter()
        .map(|p| ((p[3] as u32) << 24) | ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32)
        .collect()
}

/// Corpus images as ARGB: (name, w, h, argb).
fn images(
    sizes: &[(usize, usize)],
    kinds: &[Kind],
    alphas: &[Alpha],
) -> Vec<(String, usize, usize, Vec<u32>)> {
    let mut v = Vec::new();
    let mut seed = 1u64;
    for &k in kinds {
        for &a in alphas {
            for &(w, h) in sizes {
                seed += 1;
                v.push((
                    format!("{k:?}/{a:?}/{w}x{h}"),
                    w,
                    h,
                    to_argb(&image(k, a, w, h, seed)),
                ));
            }
        }
    }
    // Random noise with a skewed channel distribution (lots of small residuals) as well.
    let mut r = Rng(0xabcdef);
    for &(w, h) in sizes {
        let px: Vec<u32> = (0..w * h)
            .map(|_| {
                let base = r.next() as u32;
                let m = (r.next() as u32) & 0x07070707;
                (base & 0xf0f0f0f0 | m) | 0xff00_0000
            })
            .collect();
        v.push((format!("skewed/{w}x{h}"), w, h, px));
    }
    v
}

#[test]
fn enc_vp8l_a_near_lossless() {
    let sizes = [
        (1, 1),
        (7, 5),
        (63, 63),
        (64, 3),
        (3, 70),
        (70, 70),
        (100, 75),
        (129, 17),
    ];
    let mut cases = 0;
    for (name, w, h, argb) in images(&sizes, &KINDS, &[Alpha::Opaque, Alpha::Noisy]) {
        for q in 0..100 {
            // Row stride larger than the width exercises the stride handling.
            for stride in [w, w + 3] {
                let mut padded = vec![0x1234_5678u32; stride * h];
                for y in 0..h {
                    padded[y * stride..y * stride + w].copy_from_slice(&argb[y * w..y * w + w]);
                }
                let mut c = vec![0u32; w * h];
                let ok_c = unsafe {
                    shim_a_near_lossless(
                        padded.as_ptr(),
                        stride as i32,
                        w as i32,
                        h as i32,
                        q,
                        c.as_mut_ptr(),
                    )
                };
                let mut r = vec![0u32; w * h];
                let ok_r = vp8_apply_near_lossless_raw(
                    &padded,
                    w as i32,
                    h as i32,
                    stride as i32,
                    q,
                    &mut r,
                );
                assert_eq!(ok_c != 0, ok_r, "{name} q={q}");
                assert!(
                    c == r,
                    "{name} q={q} stride={stride}: near-lossless output differs"
                );
                cases += 1;
            }
        }
    }
    eprintln!("enc_vp8l_a_near_lossless: {cases} differential cases matched");
}

#[test]
fn enc_vp8l_a_optimize_sampling() {
    let mut rng = Rng(0x5151);
    let mut cases = 0;
    for _ in 0..4000 {
        let bits = 2 + rng.range(3) as i32;
        let max_bits = bits + rng.range(5) as i32;
        let fw = 1 + rng.range(200) as i32;
        let fh = 1 + rng.range(200) as i32;
        let w = ((fw + (1 << bits) - 1) >> bits) as usize;
        let h = ((fh + (1 << bits) - 1) >> bits) as usize;
        // Mostly uniform blocks of random power-of-2 size so that sub-sampling really happens.
        let sq = 1usize << rng.range(4);
        let nvals = 1 + rng.range(3);
        let mut img: Vec<u32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                ((x / sq) * 7 + (y / sq) * 13) as u32 % (nvals * 3 + 1)
            })
            .collect();
        if rng.range(4) == 0 {
            let k = rng.range((w * h) as u32) as usize;
            img[k] ^= 0x100;
        }
        let mut a = img.clone();
        let mut b = img.clone();
        let mut best_c = 0;
        let mut best_r = 0;
        unsafe { shim_a_optimize_sampling(a.as_mut_ptr(), fw, fh, bits, max_bits, &mut best_c) };
        vp8l_optimize_sampling(&mut b, fw, fh, bits, max_bits, &mut best_r);
        assert_eq!(best_c, best_r);
        let n =
            (((fw + (1 << best_c) - 1) >> best_c) * ((fh + (1 << best_c) - 1) >> best_c)) as usize;
        assert_eq!(a[..n], b[..n]);
        cases += 1;
    }
    eprintln!("enc_vp8l_a_optimize_sampling: {cases} differential cases matched");
}

#[test]
fn enc_vp8l_a_residual_image() {
    let sizes = [
        (1, 1),
        (2, 3),
        (7, 5),
        (17, 19),
        (33, 31),
        (64, 64),
        (100, 75),
        (129, 17),
        (200, 131),
    ];
    let bit_ranges = [
        (2, 2),
        (2, 3),
        (3, 3),
        (2, 5),
        (4, 4),
        (3, 6),
        (2, 9),
        (5, 9),
    ];
    let kinds = [
        Kind::Gradient,
        Kind::Noise,
        Kind::Photo,
        Kind::Palette4,
        Kind::Flat,
        Kind::Text,
    ];
    let mut cases = 0;
    for (name, w, h, argb) in images(
        &sizes,
        &kinds,
        &[Alpha::Opaque, Alpha::Binary, Alpha::Noisy],
    ) {
        let mut rng = Rng(w as u64 * 1000 + h as u64 + 7);
        for &(min_bits, max_bits) in &bit_ranges {
            for &low_effort in &[0, 1] {
                for &near_lossless in &[100, 80, 60, 40, 0] {
                    for &exact in &[0, 1] {
                        // Subsample the combinations to keep the run short.
                        if rng.range(3) != 0 {
                            continue;
                        }
                        let usg = rng.range(2) as i32;
                        let nimg = (((w + 3) >> 2) * ((h + 3) >> 2)) + 8;
                        let mut a = argb.clone();
                        let mut ia = vec![0u32; nimg];
                        let mut best_c = 0;
                        let ok_c = unsafe {
                            shim_a_residual_image(
                                w as i32,
                                h as i32,
                                min_bits,
                                max_bits,
                                low_effort,
                                a.as_mut_ptr(),
                                ia.as_mut_ptr(),
                                near_lossless,
                                exact,
                                usg,
                                &mut best_c,
                            )
                        };
                        let mut b = argb.clone();
                        let mut ib = vec![0u32; nimg];
                        let mut best_r = 0;
                        let mut prog = EncProgress::default();
                        let ok_r = vp8l_residual_image(
                            w as i32,
                            h as i32,
                            min_bits,
                            max_bits,
                            low_effort,
                            &mut b,
                            &mut ib,
                            near_lossless,
                            exact,
                            usg,
                            &mut prog,
                            100,
                            &mut best_r,
                        );
                        let ctx = format!(
                            "{name} bits={min_bits}..{max_bits} le={low_effort} nl={near_lossless} ex={exact} usg={usg}"
                        );
                        assert_eq!(ok_c != 0, ok_r, "{ctx}");
                        assert_eq!(best_c, best_r, "{ctx}: best_bits");
                        let n = (((w as i32 + (1 << best_c) - 1) >> best_c)
                            * ((h as i32 + (1 << best_c) - 1) >> best_c))
                            as usize;
                        assert!(ia[..n] == ib[..n], "{ctx}: predictor image");
                        assert!(a == b, "{ctx}: residuals");
                        cases += 1;
                    }
                }
            }
        }
    }
    eprintln!("enc_vp8l_a_residual_image: {cases} differential cases matched");
}

#[test]
fn enc_vp8l_a_color_space_transform() {
    let sizes = [
        (1, 1),
        (7, 5),
        (17, 19),
        (64, 64),
        (100, 75),
        (129, 17),
        (200, 131),
    ];
    let mut cases = 0;
    for (name, w, h, argb) in images(&sizes, &KINDS, &[Alpha::Opaque, Alpha::Noisy]) {
        for bits in [2, 3, 4, 5, 6] {
            for quality in [0, 20, 40, 60, 80, 100] {
                let nimg = (((w + (1 << bits) - 1) >> bits) * ((h + (1 << bits) - 1) >> bits)) + 4;
                let mut a = argb.clone();
                let mut ia = vec![0u32; nimg];
                let mut best_c = 0;
                let ok_c = unsafe {
                    shim_a_color_space_transform(
                        w as i32,
                        h as i32,
                        bits,
                        quality,
                        a.as_mut_ptr(),
                        ia.as_mut_ptr(),
                        &mut best_c,
                    )
                };
                let mut b = argb.clone();
                let mut ib = vec![0u32; nimg];
                let mut best_r = 0;
                let mut prog = EncProgress::default();
                let ok_r = vp8l_color_space_transform(
                    w as i32,
                    h as i32,
                    bits,
                    quality,
                    &mut b,
                    &mut ib,
                    &mut prog,
                    100,
                    &mut best_r,
                );
                let ctx = format!("{name} bits={bits} q={quality}");
                assert_eq!(ok_c != 0, ok_r, "{ctx}");
                assert_eq!(best_c, best_r, "{ctx}: best_bits");
                let n = (((w as i32 + (1 << best_c) - 1) >> best_c)
                    * ((h as i32 + (1 << best_c) - 1) >> best_c)) as usize;
                assert!(ia[..n] == ib[..n], "{ctx}: transform image");
                assert!(a == b, "{ctx}: transformed pixels");
                cases += 1;
            }
        }
    }
    eprintln!("enc_vp8l_a_color_space_transform: {cases} differential cases matched");
}

// ---------------------------------------------------------------------------------------------------------
// Whole-encoder comparisons (need enc-vp8l-b's backward references / histogram code).

fn params_array(quality: i32, method: i32, hint: i32, near: i32, exact: i32) -> [i32; 6] {
    [quality * 100, method, hint, near, exact, 0]
}

fn rust_config(p: &[i32; 6]) -> WebPConfig {
    WebPConfig {
        lossless: 1,
        quality: p[0] as f32 / 100.0,
        method: p[1],
        image_hint: p[2],
        near_lossless: p[3],
        exact: p[4],
        thread_level: p[5],
        ..Default::default()
    }
}

fn make_pic(
    argb: &[u32],
    w: usize,
    h: usize,
) -> (
    WebPPicture,
    std::rc::Rc<std::cell::RefCell<webp::enc::picture::WebPMemoryWriter>>,
) {
    let mut pic = WebPPicture {
        use_argb: 1,
        width: w as i32,
        height: h as i32,
        argb: argb.to_vec().into(),
        argb_stride: w as i32,
        stats: Some(Default::default()),
        ..Default::default()
    };
    let wr = pic.set_memory_writer();
    (pic, wr)
}

fn compare_encode_image(
    name: &str,
    argb: &[u32],
    w: usize,
    h: usize,
    p: &[i32; 6],
) -> Option<String> {
    let mut out = vec![0u8; w * h * 8 + 4096];
    let mut err = 0i32;
    let mut stats = [0i32; 10];
    let n = unsafe {
        shim_a_encode_image(
            argb.as_ptr(),
            w as i32,
            w as i32,
            h as i32,
            p.as_ptr(),
            out.as_mut_ptr(),
            out.len(),
            &mut err,
            stats.as_mut_ptr(),
        )
    };
    let cfg = rust_config(p);
    let (mut pic, wr) = make_pic(argb, w, h);
    let ok = vp8l_encode_image(&cfg, &mut pic);
    let ctx = format!("{name} params={p:?}");
    if ok != (n != 0) {
        return Some(format!("{ctx}: success differs"));
    }
    if pic.error_code as i32 != err {
        return Some(format!("{ctx}: error code differs"));
    }
    if n != 0 {
        let w = wr.borrow();
        if w.bytes() != &out[..n] {
            let s = pic.stats.unwrap();
            let rs = [
                s.lossless_features as i32,
                s.histogram_bits,
                s.transform_bits,
                s.cross_color_transform_bits,
                s.cache_bits,
                s.palette_size,
                s.lossless_size,
                s.lossless_hdr_size,
                s.lossless_data_size,
                s.coded_size,
            ];
            let first = w
                .bytes()
                .iter()
                .zip(&out[..n])
                .skip(21)
                .position(|(a, b)| a != b)
                .map(|x| x + 21);
            if std::env::var("VP8L_A_DUMP").is_ok() {
                let dr = webp_oracle::decode(w.bytes(), 1, &[]);
                let dc = webp_oracle::decode(&out[..n], 1, &[]);
                eprintln!(
                    "decode status rust {} C {} equal pixels {}",
                    dr.status,
                    dc.status,
                    dr.bytes == dc.bytes
                );
                eprintln!("rust {:02x?}", &w.bytes()[20..90.min(w.bytes().len())]);
                eprintln!("C    {:02x?}", &out[20..90.min(n)]);
            }
            return Some(format!("{ctx}: bitstream differs (rust {} bytes, C {} bytes, first differing byte {first:?}) stats rust {rs:?} C {stats:?}", w.size, n));
        }
        let s = pic.stats.unwrap();
        let rs = [
            s.lossless_features as i32,
            s.histogram_bits,
            s.transform_bits,
            s.cross_color_transform_bits,
            s.cache_bits,
            s.palette_size,
            s.lossless_size,
            s.lossless_hdr_size,
            s.lossless_data_size,
            s.coded_size,
        ];
        if rs != stats {
            return Some(format!("{ctx}: stats differ rust {rs:?} C {stats:?}"));
        }
    }
    None
}

fn report(test: &str, cases: usize, failures: Vec<String>) {
    for f in failures.iter().take(15) {
        eprintln!("MISMATCH {f}");
    }
    assert!(
        failures.is_empty(),
        "{test}: {} of {cases} cases differ",
        failures.len()
    );
    eprintln!("{test}: {cases} differential cases matched");
}

#[test]
fn enc_vp8l_a_encode_image() {
    let sizes = [
        (1, 1),
        (2, 3),
        (7, 5),
        (17, 19),
        (31, 33),
        (64, 64),
        (100, 75),
        (129, 17),
        (257, 131),
    ];
    let mut cases = 0;
    let mut failures = Vec::new();
    let mut rng = Rng(0x1357);
    for (name, w, h, argb) in images(&sizes, &KINDS, &ALPHAS) {
        for _ in 0..3 {
            let quality = [0, 25, 50, 75, 90, 100][rng.range(6) as usize];
            let method = rng.range(7) as i32;
            let hint = [0, 3][rng.range(2) as usize];
            let near = [100, 100, 60, 0][rng.range(4) as usize];
            let exact = rng.range(2) as i32;
            failures.extend(compare_encode_image(
                &name,
                &argb,
                w,
                h,
                &params_array(quality, method, hint, near, exact),
            ));
            cases += 1;
        }
    }
    report("enc_vp8l_a_encode_image", cases, failures);
}

#[test]
fn enc_vp8l_a_encode_image_methods_quality_grid() {
    // Every (method, quality) pair on a few image kinds: covers the crunch-config selection paths
    // (low effort, guessed best transform, method 5 no-cache, method 6 / quality 100 brute force).
    let mut cases = 0;
    let mut failures = Vec::new();
    let sizes = [(64, 64), (100, 75), (33, 21)];
    for (name, w, h, argb) in images(
        &sizes,
        &[
            Kind::Photo,
            Kind::Palette4,
            Kind::Palette200,
            Kind::Text,
            Kind::Blocks,
        ],
        &[Alpha::Opaque, Alpha::Smooth],
    ) {
        for method in 0..=6 {
            for quality in [0, 30, 50, 80, 100] {
                failures.extend(compare_encode_image(
                    &name,
                    &argb,
                    w,
                    h,
                    &params_array(quality, method, 0, 100, 0),
                ));
                cases += 1;
            }
        }
    }
    report(
        "enc_vp8l_a_encode_image_methods_quality_grid",
        cases,
        failures,
    );
}

#[test]
fn enc_vp8l_a_encode_stream() {
    let sizes = [(7, 5), (31, 33), (100, 75), (129, 17)];
    let mut cases = 0;
    let mut failures = Vec::new();
    let mut rng = Rng(0x2468);
    for (name, w, h, argb) in images(&sizes, &KINDS, &[Alpha::Opaque, Alpha::Binary]) {
        let quality = [25, 75, 100][rng.range(3) as usize];
        let method = rng.range(7) as i32;
        let near = [100, 60][rng.range(2) as usize];
        let p = params_array(quality, method, 0, near, 0);
        let mut out = vec![0u8; w * h * 8 + 4096];
        let mut err = 0i32;
        let n = unsafe {
            shim_a_encode_stream(
                argb.as_ptr(),
                w as i32,
                w as i32,
                h as i32,
                p.as_ptr(),
                out.as_mut_ptr(),
                out.len(),
                &mut err,
            )
        };
        let cfg = rust_config(&p);
        let (mut pic, _wr) = make_pic(&argb, w, h);
        let (mut bw, _) = VP8LBitWriter::init(0);
        let ok = vp8l_encode_stream(&cfg, &mut pic, &mut bw);
        assert_eq!(ok, n != 0, "{name} {p:?}");
        assert_eq!(pic.error_code as i32, err);
        if n != 0 {
            let _ = bw.finish();
            if bw.buf[..bw.num_bytes()] != out[..n] {
                failures.push(format!("{name} {p:?}: stream differs"));
            }
        }
        cases += 1;
    }
    report("enc_vp8l_a_encode_stream", cases, failures);
}

/// THE key test: lossless entries of `encoder_settings()` x image kinds x alphas x sizes, our `VP8LEncodeImage` on
/// the ARGB picture `WebPEncode` builds, against the bytes the original `WebPEncode` (through the facade)
/// produces.
#[test]
fn enc_vp8l_a_encode_vs_webp_encode() {
    use webp_difftest::{encoder_settings, SIZES};
    let mut cases = 0;
    let mut failures = Vec::new();
    for (sname, params) in encoder_settings().into_iter().filter(|(_, p)| p[0] == 1) {
        let get = |i: usize, d: i32| params.get(i).copied().filter(|&v| v != -1).unwrap_or(d);
        let p6 = [
            get(1, 7500) / 100 * 100,
            get(2, 4),
            get(3, 0),
            get(22, 100),
            get(23, 0),
            get(20, 0),
        ];
        let cfg = rust_config(&p6);
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &a) in ALPHAS.iter().enumerate() {
                for (zi, &(w, h)) in SIZES.iter().enumerate() {
                    let seed = (ki * 100 + ai * 10 + zi) as u64 + 77;
                    let rgba = image(k, a, w, h, seed);
                    let reference =
                        webp_oracle::encode(&rgba, w as i32, h as i32, (w * 4) as i32, 0, &params);
                    let mut argb = to_argb(&rgba);
                    if cfg.exact == 0 {
                        // WebPEncode: WebPReplaceTransparentPixels(pic, 0)
                        for p in argb.iter_mut() {
                            if (*p >> 24) == 0 {
                                *p = 0;
                            }
                        }
                    }
                    let (mut pic, wr) = make_pic(&argb, w, h);
                    let ok = vp8l_encode_image(&cfg, &mut pic);
                    cases += 1;
                    match reference {
                        Ok(bytes) => {
                            if !ok || wr.borrow().bytes() != &bytes[..] {
                                failures.push(format!("{sname}/{k:?}/{a:?}/{w}x{h}: bytes differ"));
                            }
                        }
                        Err(e) => {
                            if ok {
                                failures.push(format!("{sname}/{k:?}/{a:?}/{w}x{h}: C failed ({e}) but Rust succeeded"));
                            }
                        }
                    }
                }
            }
        }
    }
    report("enc_vp8l_a_encode_vs_webp_encode", cases, failures);
}
