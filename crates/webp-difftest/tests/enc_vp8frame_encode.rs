//! THE KEY TEST: full lossy encodes (`webp::enc::webp::encode`) against the original `WebPEncode`
//! (`webp_oracle::encode`) over a grid of settings x image kinds x alpha modes x sizes; bytes (or the error
//! code) must match exactly.
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS, SIZES};
use webp_oracle as oracle;

fn run(
    name: &str,
    params: &[i32],
    kind: Kind,
    alpha: Alpha,
    w: usize,
    h: usize,
    seed: u64,
) -> Result<(), String> {
    let img = image(kind, alpha, w, h, seed);
    let c = oracle::encode(&img, w as i32, h as i32, (w * 4) as i32, 0, params);
    let r = match std::panic::catch_unwind(|| {
        webp::enc::webp::encode(&img, w as i32, h as i32, (w * 4) as i32, 0, params)
    }) {
        Ok(r) => r,
        Err(e) => {
            let msg = e
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| e.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            return Err(format!(
                "{name}/{kind:?}/{alpha:?}/{w}x{h}: Rust panicked: {msg}"
            ));
        }
    };
    if c != r {
        let desc = match (&c, &r) {
            (Ok(a), Ok(b)) => {
                let first = a.iter().zip(b.iter()).position(|(x, y)| x != y);
                format!(
                    "bytes differ: C {} bytes, Rust {} bytes, first diff at {:?}",
                    a.len(),
                    b.len(),
                    first
                )
            }
            _ => format!(
                "C {:?} vs Rust {:?}",
                c.as_ref().map(|v| v.len()),
                r.as_ref().map(|v| v.len())
            ),
        };
        return Err(format!("{name}/{kind:?}/{alpha:?}/{w}x{h}: {desc}"));
    }
    Ok(())
}

/// Builds a facade parameter vector from (index, value) pairs (-1 = keep the libwebp default).
fn params(kv: &[(usize, i32)]) -> Vec<i32> {
    let n = kv.iter().map(|&(i, _)| i + 1).max().unwrap_or(0);
    let mut v = vec![-1; n];
    for &(i, x) in kv {
        v[i] = x;
    }
    v
}

// facade indices
const QUALITY: usize = 1;
const METHOD: usize = 2;
const HINT: usize = 3;
const TARGET_SIZE: usize = 4;
const TARGET_PSNR: usize = 5;
const SEGMENTS: usize = 6;
const SNS: usize = 7;
const FILTER_STRENGTH: usize = 8;
const FILTER_SHARPNESS: usize = 9;
const FILTER_TYPE: usize = 10;
const AUTOFILTER: usize = 11;
const ALPHA_COMPRESSION: usize = 12;
const ALPHA_FILTERING: usize = 13;
const ALPHA_QUALITY: usize = 14;
const PASS: usize = 15;
const PREPROCESSING: usize = 16;
const PARTITIONS: usize = 17;
const PARTITION_LIMIT: usize = 18;
const EMULATE_JPEG: usize = 19;
const LOW_MEMORY: usize = 21;
const EXACT: usize = 23;
const SHARP_YUV: usize = 25;
const QMIN: usize = 26;
const QMAX: usize = 27;

fn lossy_grid() -> Vec<(String, Vec<i32>)> {
    let mut v: Vec<(String, Vec<i32>)> = webp_difftest::encoder_settings()
        .into_iter()
        .filter(|(_, p)| p[0] == 0)
        .collect();
    for m in 0..=6 {
        for q in [0, 10, 30, 50, 75, 95, 100] {
            v.push((
                format!("m{m}-q{q}"),
                params(&[(0, 0), (QUALITY, q * 100), (METHOD, m)]),
            ));
        }
    }
    for parts in 0..=3 {
        for m in [0, 4, 6] {
            v.push((
                format!("partitions{parts}-m{m}"),
                params(&[(0, 0), (METHOD, m), (PARTITIONS, parts)]),
            ));
        }
    }
    for seg in 1..=4 {
        for sns in [0, 50, 100] {
            v.push((
                format!("seg{seg}-sns{sns}"),
                params(&[(0, 0), (SEGMENTS, seg), (SNS, sns)]),
            ));
        }
    }
    for fs in [0, 20, 60, 100] {
        for ft in [0, 1] {
            for sh in [0, 3, 7] {
                v.push((
                    format!("filter{fs}-type{ft}-sharp{sh}"),
                    params(&[
                        (0, 0),
                        (FILTER_STRENGTH, fs),
                        (FILTER_TYPE, ft),
                        (FILTER_SHARPNESS, sh),
                    ]),
                ));
            }
        }
    }
    for m in [0, 3, 4, 6] {
        for ft in [0, 1] {
            v.push((
                format!("autofilter-m{m}-type{ft}"),
                params(&[(0, 0), (METHOD, m), (AUTOFILTER, 1), (FILTER_TYPE, ft)]),
            ));
        }
    }
    for ts in [200, 800, 3000, 20000] {
        for pass in [1, 3, 6] {
            for m in [2, 4, 6] {
                v.push((
                    format!("target_size{ts}-pass{pass}-m{m}"),
                    params(&[(0, 0), (METHOD, m), (TARGET_SIZE, ts), (PASS, pass)]),
                ));
            }
        }
    }
    for psnr in [2500, 3500, 4200] {
        for pass in [1, 4, 10] {
            for m in [1, 4, 6] {
                v.push((
                    format!("target_psnr{psnr}-pass{pass}-m{m}"),
                    params(&[(0, 0), (METHOD, m), (TARGET_PSNR, psnr), (PASS, pass)]),
                ));
            }
        }
    }
    for pass in [1, 2, 5, 10] {
        for m in [0, 3, 6] {
            v.push((
                format!("pass{pass}-m{m}"),
                params(&[(0, 0), (METHOD, m), (PASS, pass)]),
            ));
        }
    }
    for pre in 0..=3 {
        v.push((
            format!("preprocessing{pre}"),
            params(&[(0, 0), (PREPROCESSING, pre)]),
        ));
    }
    for hint in 0..=3 {
        v.push((format!("hint{hint}"), params(&[(0, 0), (HINT, hint)])));
    }
    for (name, kv) in [
        ("alpha-nocomp", vec![(ALPHA_COMPRESSION, 0)]),
        ("alpha-comp", vec![(ALPHA_COMPRESSION, 1)]),
        ("alpha-q0", vec![(ALPHA_QUALITY, 0)]),
        ("alpha-q50", vec![(ALPHA_QUALITY, 50)]),
        ("alpha-filter0", vec![(ALPHA_FILTERING, 0)]),
        ("alpha-filter2", vec![(ALPHA_FILTERING, 2)]),
        (
            "partition-limit50",
            vec![(PARTITION_LIMIT, 50), (METHOD, 6)],
        ),
        (
            "partition-limit100",
            vec![(PARTITION_LIMIT, 100), (METHOD, 6)],
        ),
        ("emulate-jpeg", vec![(EMULATE_JPEG, 1)]),
        ("low-memory", vec![(LOW_MEMORY, 1)]),
        ("exact", vec![(EXACT, 1)]),
        ("sharp-yuv", vec![(SHARP_YUV, 1)]),
        (
            "qmin20-qmax60",
            vec![(QMIN, 20), (QMAX, 60), (QUALITY, 9000)],
        ),
        ("qmin0-qmax10", vec![(QMIN, 0), (QMAX, 10), (QUALITY, 9000)]),
    ] {
        let mut kv2 = vec![(0, 0)];
        kv2.extend(kv);
        v.push((name.to_string(), params(&kv2)));
    }
    v
}

fn random_params(rng: &mut Rng) -> Vec<i32> {
    let mut kv = vec![
        (0usize, 0i32),
        (QUALITY, rng.range(10001) as i32),
        (METHOD, rng.range(7) as i32),
    ];
    fn maybe(kv: &mut Vec<(usize, i32)>, rng: &mut Rng, i: usize, n: u32, base: i32) {
        if rng.range(3) == 0 {
            kv.push((i, base + rng.range(n) as i32));
        }
    }
    maybe(&mut kv, rng, SEGMENTS, 4, 1);
    maybe(&mut kv, rng, SNS, 101, 0);
    maybe(&mut kv, rng, FILTER_STRENGTH, 101, 0);
    maybe(&mut kv, rng, FILTER_SHARPNESS, 8, 0);
    maybe(&mut kv, rng, FILTER_TYPE, 2, 0);
    maybe(&mut kv, rng, AUTOFILTER, 2, 0);
    maybe(&mut kv, rng, ALPHA_COMPRESSION, 2, 0);
    maybe(&mut kv, rng, ALPHA_FILTERING, 3, 0);
    maybe(&mut kv, rng, ALPHA_QUALITY, 101, 0);
    maybe(&mut kv, rng, PARTITIONS, 4, 0);
    maybe(&mut kv, rng, PREPROCESSING, 4, 0);
    if rng.range(6) == 0 {
        kv.push((TARGET_SIZE, 100 + rng.range(30000) as i32));
        kv.push((PASS, 1 + rng.range(8) as i32));
    }
    if rng.range(8) == 0 {
        kv.push((TARGET_PSNR, 2000 + rng.range(2500) as i32));
        kv.push((PASS, 1 + rng.range(8) as i32));
    }
    if rng.range(8) == 0 {
        kv.push((PASS, 1 + rng.range(10) as i32));
    }
    // later pushes win for duplicates
    let mut dedup: Vec<(usize, i32)> = Vec::new();
    for (i, x) in kv {
        dedup.retain(|&(j, _)| j != i);
        dedup.push((i, x));
    }
    params(&dedup)
}

/// Runs `cases` on all cores; returns the failures.
fn run_all(cases: Vec<(String, Vec<i32>, Kind, Alpha, usize, usize, u64)>) -> Vec<String> {
    let n = cases.len();
    let nt = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let cases = std::sync::Arc::new(cases);
    let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..nt {
        let (cases, next) = (cases.clone(), next.clone());
        handles.push(std::thread::spawn(move || {
            let mut fails = Vec::new();
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let (name, p, k, a, w, h, seed) = &cases[i];
                if let Err(e) = run(name, p, *k, *a, *w, *h, *seed) {
                    fails.push(e);
                }
            }
            fails
        }));
    }
    handles
        .into_iter()
        .flat_map(|h| h.join().unwrap())
        .collect()
}

fn report(what: &str, n: usize, fails: Vec<String>) {
    for f in fails.iter().take(25) {
        eprintln!("FAIL {f}");
    }
    let panics = fails.iter().filter(|f| f.contains("Rust panicked")).count();
    assert!(
        fails.is_empty(),
        "{what}: {} of {n} cases differ ({panics} Rust panics, {} byte/status mismatches)",
        fails.len(),
        fails.len() - panics
    );
    println!("{n} differential cases matched ({what})");
}

#[test]
fn enc_vp8frame_encode_smoke() {
    run(
        "smoke",
        &[0, 7500, 4],
        Kind::Photo,
        Alpha::Opaque,
        64,
        64,
        1,
    )
    .unwrap();
}

fn grid(alpha_images: bool) -> Vec<(String, Vec<i32>, Kind, Alpha, usize, usize, u64)> {
    let settings = lossy_grid();
    let mut cases = Vec::new();
    let mut n = 0usize;
    for (si, (name, p)) in settings.iter().enumerate() {
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &a) in ALPHAS.iter().enumerate() {
                if (a != Alpha::Opaque) != alpha_images {
                    continue;
                }
                n += 1;
                // alpha grid: a rotating subset of the (kind, alpha) pairs per setting keeps it tractable
                if alpha_images && (ki * 4 + ai + si + n) % 3 != 0 {
                    continue;
                }
                let (w, h) = SIZES[(n * 7 + si) % SIZES.len()];
                cases.push((
                    name.clone(),
                    p.clone(),
                    k,
                    a,
                    w,
                    h,
                    (si * 1000 + ki * 100 + ai * 10) as u64 + 1,
                ));
            }
        }
    }
    cases
}

/// Every lossy setting x every opaque image kind on a rotating size.
#[test]
fn enc_vp8frame_encode_grid() {
    let cases = grid(false);
    let n = cases.len();
    report("lossy settings grid, opaque", n, run_all(cases));
}

/// Same grid on images with alpha (ALPH chunk: needs the VP8L alpha coder).
#[test]
fn enc_vp8frame_encode_grid_alpha() {
    let cases = grid(true);
    let n = cases.len();
    report("lossy settings grid, alpha", n, run_all(cases));
}

fn random_cases(
    alpha_images: bool,
    count: usize,
    seed: u64,
) -> Vec<(String, Vec<i32>, Kind, Alpha, usize, usize, u64)> {
    let mut rng = Rng(seed);
    let mut cases = Vec::new();
    for i in 0..count {
        let p = random_params(&mut rng);
        let k = KINDS[rng.range(KINDS.len() as u32) as usize];
        let a = if alpha_images {
            ALPHAS[1 + rng.range(3) as usize]
        } else {
            Alpha::Opaque
        };
        let (w, h) = SIZES[rng.range(SIZES.len() as u32) as usize];
        cases.push((format!("random#{i} {p:?}"), p, k, a, w, h, 5000 + i as u64));
    }
    cases
}

/// Random combinations of all lossy options on random opaque images / sizes.
#[test]
fn enc_vp8frame_encode_random() {
    let cases = random_cases(false, 3000, 0x00c0_ffee_d00d_0001);
    let n = cases.len();
    report("random option combinations, opaque", n, run_all(cases));
}

/// Random combinations of all lossy options on images with alpha.
#[test]
fn enc_vp8frame_encode_random_alpha() {
    let cases = random_cases(true, 600, 0x00c0_ffee_d00d_0002);
    let n = cases.len();
    report("random option combinations, alpha", n, run_all(cases));
}
