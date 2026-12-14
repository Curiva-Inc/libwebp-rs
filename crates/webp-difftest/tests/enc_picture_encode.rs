//! END-TO-END differential test: `webp::enc::webp::encode` against the original `WebPEncode` (through the
//! facade in crates/webp-oracle/c/facade_enc.c). Output bytes must be byte-identical and decode with the oracle
//! to the same pixels.
use webp_difftest::{encoder_settings, image, ALPHAS, KINDS, SIZES};
use webp_oracle as oracle;

/// Extra facade parameter vectors exercising the pieces owned by enc-picture (dithering, sharp YUV, alpha
/// options, exact, partitions, search loops, config knobs). Index meaning: see facade_enc.c.
fn extra_settings() -> Vec<(String, Vec<i32>)> {
    let m = -1;
    let mut v: Vec<(String, Vec<i32>)> = Vec::new();
    let mut p = |name: &str, f: &dyn Fn(&mut Vec<i32>)| {
        let mut a = vec![m; 29];
        f(&mut a);
        v.push((name.to_string(), a));
    };
    for pre in [1, 2, 4, 6, 7] {
        p(&format!("pre{pre}"), &|a| {
            a[0] = 0;
            a[1] = 6000;
            a[2] = 4;
            a[16] = pre;
        });
    }
    for q in [0, 30, 97, 100] {
        p(&format!("dither-q{q}"), &|a| {
            a[0] = 0;
            a[1] = q * 100;
            a[2] = 3;
            a[16] = 2;
        });
    }
    for (c, f, aq) in [
        (0, 0, 100),
        (1, 0, 100),
        (1, 1, 100),
        (1, 2, 100),
        (1, 1, 50),
        (1, 2, 20),
        (0, 1, 70),
        (1, 1, 0),
    ] {
        p(&format!("alpha-c{c}-f{f}-q{aq}"), &|a| {
            a[0] = 0;
            a[1] = 7000;
            a[2] = 4;
            a[12] = c;
            a[13] = f;
            a[14] = aq;
        });
    }
    for m_ in [0, 3, 6] {
        p(&format!("alpha-m{m_}"), &|a| {
            a[0] = 0;
            a[1] = 7000;
            a[2] = m_;
            a[14] = 90;
        });
    }
    p("exact", &|a| {
        a[0] = 0;
        a[1] = 7500;
        a[23] = 1;
    });
    p("lossless-exact", &|a| {
        a[0] = 1;
        a[1] = 7500;
        a[2] = 3;
        a[23] = 1;
    });
    p("lossless-noexact", &|a| {
        a[0] = 1;
        a[1] = 7500;
        a[2] = 3;
        a[23] = 0;
    });
    p("argb-input-lossy", &|a| {
        a[0] = 0;
        a[1] = 7500;
        a[28] = 1;
    });
    for parts in [1, 2, 3] {
        p(&format!("partitions{parts}"), &|a| {
            a[0] = 0;
            a[1] = 7500;
            a[2] = 4;
            a[17] = parts;
        });
    }
    p("target-size", &|a| {
        a[0] = 0;
        a[2] = 4;
        a[4] = 3000;
        a[15] = 4;
    });
    p("target-psnr", &|a| {
        a[0] = 0;
        a[2] = 4;
        a[5] = 3500;
        a[15] = 5;
    });
    p("pass3", &|a| {
        a[0] = 0;
        a[1] = 5000;
        a[2] = 5;
        a[15] = 3;
    });
    p("low-memory", &|a| {
        a[0] = 0;
        a[1] = 7500;
        a[2] = 6;
        a[21] = 1;
    });
    p("filter-simple", &|a| {
        a[0] = 0;
        a[1] = 7500;
        a[10] = 0;
        a[8] = 40;
        a[9] = 3;
    });
    p("emulate-jpeg", &|a| {
        a[0] = 0;
        a[1] = 7500;
        a[19] = 1;
    });
    p("hint-photo", &|a| {
        a[0] = 1;
        a[1] = 7500;
        a[3] = 2;
    });
    p("hint-graph", &|a| {
        a[0] = 1;
        a[1] = 7500;
        a[3] = 3;
    });
    p("qmin-qmax", &|a| {
        a[0] = 0;
        a[1] = 7500;
        a[26] = 30;
        a[27] = 60;
    });
    p("invalid-quality", &|a| {
        a[0] = 0;
        a[1] = 20000;
    });
    p("invalid-method", &|a| {
        a[0] = 0;
        a[2] = 9;
    });
    v
}

/// Runs the grid restricted to settings accepted by `keep`, sampling with `stride`. Returns (cases, mismatches).
fn run(
    keep: impl Fn(&str, &[i32]) -> bool,
    stride: usize,
    fmt_rot: bool,
    only_opaque: bool,
) -> (usize, usize, Vec<String>) {
    run_with(encoder_settings(), keep, stride, fmt_rot, only_opaque)
}

fn run_with(
    settings: Vec<(String, Vec<i32>)>,
    keep: impl Fn(&str, &[i32]) -> bool,
    stride: usize,
    fmt_rot: bool,
    only_opaque: bool,
) -> (usize, usize, Vec<String>) {
    let mut both_ok = 0usize;
    let mut n = 0usize;
    let mut cases = 0usize;
    let mut bad = Vec::new();
    for (si, (sname, params)) in settings.iter().enumerate() {
        if !keep(sname, params) {
            continue;
        }
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &a) in ALPHAS.iter().enumerate() {
                if only_opaque && ai != 0 {
                    continue;
                }
                for (zi, &(w, h)) in SIZES.iter().enumerate() {
                    n += 1;
                    if !webp_difftest::keep(n, stride) {
                        continue;
                    }
                    let seed = (si * 1000 + ki * 100 + ai * 10 + zi) as u64 + 1;
                    let img = image(k, a, w, h, seed);
                    // Rotate the input format too: RGBA, BGRA, RGB, BGR.
                    let fmt = if fmt_rot { (n % 4) as i32 } else { 0 };
                    let (px, stride_b, step) = match fmt {
                        0 => (img.clone(), w * 4, 4),
                        1 => (
                            img.chunks(4)
                                .flat_map(|p| [p[2], p[1], p[0], p[3]])
                                .collect::<Vec<u8>>(),
                            w * 4,
                            4,
                        ),
                        2 => (
                            img.chunks(4)
                                .flat_map(|p| [p[0], p[1], p[2]])
                                .collect::<Vec<u8>>(),
                            w * 3,
                            3,
                        ),
                        _ => (
                            img.chunks(4)
                                .flat_map(|p| [p[2], p[1], p[0]])
                                .collect::<Vec<u8>>(),
                            w * 3,
                            3,
                        ),
                    };
                    let _ = step;
                    let c = oracle::encode(&px, w as i32, h as i32, stride_b as i32, fmt, params);
                    let r = webp::enc::webp::encode(
                        &px,
                        w as i32,
                        h as i32,
                        stride_b as i32,
                        fmt,
                        params,
                    );
                    cases += 1;
                    let name = format!("{sname}/{k:?}/{a:?}/{w}x{h}/fmt{fmt}");
                    match (&c, &r) {
                        (Ok(cb), Ok(rb)) => {
                            both_ok += 1;
                            if cb != rb {
                                bad.push(format!(
                                    "{name}: bytes differ (C {} B, Rust {} B)",
                                    cb.len(),
                                    rb.len()
                                ));
                            } else {
                                let dc = oracle::decode(cb, oracle::mode::RGBA, &[]);
                                let dr = oracle::decode(rb, oracle::mode::RGBA, &[]);
                                if dc != dr {
                                    bad.push(format!("{name}: oracle decode differs"));
                                }
                            }
                        }
                        (Err(ce), Err(re)) => {
                            if ce != re {
                                bad.push(format!("{name}: error code C {ce} Rust {re}"));
                            }
                        }
                        _ => bad.push(format!(
                            "{name}: C {:?} Rust {:?}",
                            c.as_ref().map(|v| v.len()),
                            r.as_ref().map(|v| v.len())
                        )),
                    }
                }
            }
        }
    }
    (cases, both_ok, bad)
}

fn report(what: &str, cases: usize, both_ok: usize, bad: &[String]) {
    report_min(what, cases, both_ok, bad, 90)
}

fn report_min(what: &str, cases: usize, both_ok: usize, bad: &[String], min_pct: usize) {
    for b in bad.iter().take(20) {
        eprintln!("MISMATCH {b}");
    }
    println!("{what}: {cases} differential cases ({both_ok} encoded by both, byte-compared), {} mismatches", bad.len());
    assert!(
        both_ok * 100 >= cases * min_pct,
        "too few successful encodes: {both_ok}/{cases}"
    );
    assert!(
        bad.is_empty(),
        "{} mismatches, first: {}",
        bad.len(),
        bad.first().cloned().unwrap_or_default()
    );
}

fn is_lossless(_n: &str, p: &[i32]) -> bool {
    p.first() == Some(&1)
}

#[test]
fn enc_picture_encode_lossless_matches_c() {
    let (n, ok, bad) = run(is_lossless, 7, true, false);
    report("lossless", n, ok, &bad);
}

#[test]
fn enc_picture_encode_lossy_matches_c() {
    let (n, ok, bad) = run(|a, b| !is_lossless(a, b), 11, true, false);
    report("lossy", n, ok, &bad);
}

#[test]
fn enc_picture_encode_lossy_opaque_matches_c() {
    let (n, ok, bad) = run(|a, b| !is_lossless(a, b), 3, true, true);
    report("lossy opaque", n, ok, &bad);
}

#[test]
fn enc_picture_encode_extra_settings_opaque_match_c() {
    let (n, ok, bad) = run_with(extra_settings(), |_, _| true, 5, true, true);
    // the two invalid settings are expected to fail identically in both
    report_min("extra settings opaque", n, ok, &bad, 80);
}

#[test]
fn enc_picture_encode_extra_settings_alpha_match_c() {
    let (n, ok, bad) = run_with(extra_settings(), |_, _| true, 9, true, false);
    report_min("extra settings with alpha", n, ok, &bad, 80);
}

/// Wider sampling; run with `cargo test --release -- --ignored`.
#[test]
#[ignore]
fn enc_picture_encode_full_grid() {
    let (n, ok, bad) = run(|_, _| true, 1, true, false);
    report("full grid", n, ok, &bad);
}
