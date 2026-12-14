//! Differential tests of the multi-threaded encoder (`config.thread_level = 1`): the alpha worker, the two-job
//! macroblock analysis and the side-thread crunch configs of the lossless encoder. The Rust port with
//! `thread_level = 1` must produce the same bytes as the original C built with pthreads and `thread_level = 1`,
//! which in turn must equal the single-thread encode (libwebp's contract).
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS};
use webp_oracle as oracle;

type Enc = Result<Vec<u8>, i32>;

fn with_thread(params: &[i32], t: i32) -> Vec<i32> {
    let mut p = params.to_vec();
    if p.len() < 21 {
        p.resize(21, -1);
    }
    p[20] = t;
    p
}

/// Encodes with C and Rust, thread_level 0 and 1; asserts the four results are equal. Returns the bytes.
fn check(name: &str, px: &[u8], w: usize, h: usize, params: &[i32]) -> Enc {
    let (w, h) = (w as i32, h as i32);
    let c0 = oracle::encode(px, w, h, w * 4, 0, &with_thread(params, 0));
    let c1 = oracle::encode(px, w, h, w * 4, 0, &with_thread(params, 1));
    let r0 = webp::enc::webp::encode(px, w, h, w * 4, 0, &with_thread(params, 0));
    let r1 = webp::enc::webp::encode(px, w, h, w * 4, 0, &with_thread(params, 1));
    assert_eq!(c0, c1, "C: thread_level changed the output ({name})");
    assert_eq!(c0, r0, "Rust single-thread differs from C ({name})");
    assert_eq!(
        c1, r1,
        "Rust thread_level=1 differs from C thread_level=1 ({name})"
    );
    assert_eq!(r0, r1, "Rust: thread_level changed the output ({name})");
    r1
}

/// Sizes with at least 3 macroblock rows (the analysis only splits when `split_row >= 2`).
const SIZES: [(usize, usize); 7] = [
    (17, 33),
    (64, 64),
    (100, 75),
    (129, 49),
    (257, 131),
    (320, 240),
    (31, 200),
];

#[test]
fn threads_enc_lossy_matches() {
    let mut cases = 0usize;
    let mut ok = 0usize;
    let mut n = 0u64;
    for q in [10, 50, 90] {
        for m in [0, 1, 2, 4, 6] {
            for segs in [1, 4] {
                for (ki, &k) in KINDS.iter().enumerate() {
                    for (ai, &a) in ALPHAS.iter().enumerate() {
                        n += 1;
                        if !webp_difftest::keep(n as usize, 3) {
                            continue;
                        }
                        let (w, h) = SIZES[(n as usize + ki + ai) % SIZES.len()];
                        let img = image(k, a, w, h, n);
                        let ac = (n % 2) as i32;
                        let af = (n % 3) as i32;
                        let aq = [100, 60, 20][(n % 3) as usize];
                        let params = vec![
                            0,
                            q * 100,
                            m,
                            -1,
                            -1,
                            -1,
                            segs,
                            -1,
                            -1,
                            -1,
                            -1,
                            -1,
                            ac,
                            af,
                            aq,
                        ];
                        let name = format!(
                            "lossy q{q} m{m} s{segs} {k:?} {a:?} {w}x{h} ac{ac} af{af} aq{aq}"
                        );
                        cases += 1;
                        if check(&name, &img, w, h, &params).is_ok() {
                            ok += 1;
                        }
                    }
                }
            }
        }
    }
    eprintln!("threads_enc_lossy: {cases} differential cases matched ({ok} encoded)");
    assert!(cases > 100 && ok * 10 >= cases * 9);
}

#[test]
fn threads_enc_lossy_extras_match() {
    // analysis-heavy and loop-heavy options: emulate_jpeg_size (forces the analysis), multi-pass, target size,
    // partitions, sharp yuv, autofilter, alpha+filtering.
    let img = |k, a, w, h, s| image(k, a, w, h, s);
    let mut cases = 0;
    let settings: Vec<(&str, Vec<i32>)> = vec![
        (
            "jpeg-size",
            vec![
                0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 1,
            ],
        ),
        (
            "target-size",
            vec![
                0, -1, 4, -1, 3000, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 4,
            ],
        ),
        (
            "partitions3",
            vec![
                0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 3,
            ],
        ),
        (
            "sharp",
            vec![
                0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
                -1, -1, -1, -1, 1,
            ],
        ),
        (
            "autofilter",
            vec![0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, 1],
        ),
        (
            "alpha-best",
            vec![0, 8000, 6, -1, -1, -1, -1, -1, -1, -1, -1, -1, 1, 2, 80],
        ),
    ];
    for (name, p) in &settings {
        for (i, &(w, h)) in SIZES.iter().enumerate() {
            let a = [Alpha::Opaque, Alpha::Smooth, Alpha::Binary][i % 3];
            let im = img(Kind::Photo, a, w, h, i as u64 + 77);
            check(&format!("{name} {w}x{h} {a:?}"), &im, w, h, p).ok();
            cases += 1;
        }
    }
    eprintln!("threads_enc_lossy_extras: {cases} differential cases matched");
}

#[test]
fn threads_enc_lossless_matches() {
    // The side thread only runs when the analysis yields >= 2 crunch configs (methods >= 4 and q >= 25 try
    // several entropy modes and palette sorts); the grid below makes sure many images take that path.
    let mut cases = 0usize;
    let mut n = 0u64;
    let kinds = [
        Kind::Palette4,
        Kind::Palette200,
        Kind::Photo,
        Kind::Gradient,
        Kind::Text,
        Kind::Blocks,
        Kind::Noise,
        Kind::Flat,
    ];
    for q in [0, 25, 50, 75, 100] {
        for m in 0..=6 {
            for (ki, &k) in kinds.iter().enumerate() {
                n += 1;
                if (n % 2) == 1 && m < 4 {
                    continue;
                }
                let a = ALPHAS[(n as usize + ki) % 4];
                let (w, h) = SIZES[(n as usize) % SIZES.len()];
                let img = image(k, a, w, h, n);
                let params = vec![1, q * 100, m];
                check(
                    &format!("lossless q{q} m{m} {k:?} {a:?} {w}x{h}"),
                    &img,
                    w,
                    h,
                    &params,
                )
                .unwrap();
                cases += 1;
            }
        }
    }
    // hints, near-lossless and delta palette
    let mut rng = Rng(0x5eed);
    for i in 0..60u64 {
        let k = kinds[rng.range(kinds.len() as u32) as usize];
        let a = ALPHAS[rng.range(4) as usize];
        let (w, h) = SIZES[rng.range(SIZES.len() as u32) as usize];
        let img = image(k, a, w, h, 900 + i);
        let mut params = vec![
            1,
            [3000, 7500, 10000][rng.range(3) as usize],
            4 + rng.range(3) as i32,
        ];
        params.resize(25, -1);
        params[3] = rng.range(4) as i32; // image_hint
        params[22] = [-1, 60, 90][rng.range(3) as usize]; // near_lossless
        params[23] = rng.range(2) as i32; // exact
        params[24] = rng.range(2) as i32; // use_delta_palette
        check(
            &format!("lossless-opts {i} {k:?} {a:?} {w}x{h} {params:?}"),
            &img,
            w,
            h,
            &params,
        )
        .unwrap();
        cases += 1;
    }
    eprintln!("threads_enc_lossless: {cases} differential cases matched");
    assert!(cases > 100);
}
