// Real-corpus differential tests of the command-line tools: the Rust ports against the original C tools (built
// from oracle/libwebp with CMake, see common/mod.rs) on every file of Google's libwebp-test-data
// ($WEBP_TEST_DATA, see cargo xtask fetch-test-data). Compared per case: exit code, stdout and stderr (timings
// normalised) and the bytes of every output file.
//
// Paths: dwebp (all output formats and options), dwebp output md5 vs the corpus' libwebp_tests.md5, webpinfo,
// webpmux (info/get/strip/set/frame assembly), cwebp (an option matrix on every image, also PAM/PPM/PGM/BMP/TIFF/
// PNG inputs), img2webp (animations of real frames), webp_quality.
// Not covered: gif2webp / anim_dump / anim_diff (the corpus has no GIF).
// PNG, JPEG and TIFF readers/writers are being replaced by another worker: for those paths the comparison goes
// through the existing implementations, and a difference caused by a codec the C tools were built without is
// reported as such by the failure message (see the per-path counts).
//
// Default `cargo test`: fast subset; `WEBP_FULL=1` or `-- --ignored`: every case.
mod common;
use common::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use webp_difftest::real::{self, RealFile};
use webp_difftest::Rng;

const HUGE: usize = 1_500_000;

#[derive(Default)]
struct Count {
    cases: AtomicUsize,
    matched: AtomicUsize,
    failures: Mutex<Vec<String>>,
}

impl Count {
    fn case(&self, tool: &str, args: &[&str], inputs: &[(&str, &[u8])], stdin: &[u8]) {
        self.cases.fetch_add(1, Ordering::Relaxed);
        match diff_case(tool, args, inputs, stdin) {
            Ok(()) => {
                self.matched.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => self.failures.lock().unwrap().push(e),
        }
    }
    fn finish(&self, path: &str) {
        let cases = self.cases.load(Ordering::Relaxed);
        let matched = self.matched.load(Ordering::Relaxed);
        let f = self.failures.lock().unwrap();
        println!("REAL-CORPUS {path}: {cases} differential cases, {matched} matched, {} mismatches", cases - matched);
        for m in f.iter().take(12) {
            eprintln!("---\n{m}");
        }
        assert!(f.is_empty(), "{path}: {} mismatches", f.len());
    }
}

fn threads() -> usize {
    std::env::var("WEBP_RC_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(4)
}

fn par<T: Sync>(items: &[T], f: impl Fn(usize, &T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads() {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                f(i, &items[i]);
            });
        }
    });
}

/// Whether the ORIGINAL C tools (built from oracle/libwebp by common/mod.rs) can write PNG / read PNG / read TIFF.
/// This host has the libpng/libtiff/libjpeg runtime libraries but no headers, so CMake builds the C tools without
/// them: those comparisons cannot be made here and are skipped (and printed as skipped), not passed.
fn c_supports(kind: &str) -> bool {
    use std::sync::OnceLock;
    static CACHE: OnceLock<Mutex<std::collections::HashMap<String, bool>>> = OnceLock::new();
    let m = CACHE.get_or_init(Default::default);
    if let Some(&v) = m.lock().unwrap().get(kind) {
        return v;
    }
    let dir = real::test_data_dir().unwrap();
    let (tool, args, input): (&str, Vec<&str>, Vec<u8>) = match kind {
        "png-write" => ("dwebp", vec!["in.webp", "-png", "-o", "out.png"], std::fs::read(dir.join("small_1x1.webp")).unwrap()),
        "png-read" => ("cwebp", vec!["in.png", "-o", "out.webp"], std::fs::read(dir.join("grid.png")).unwrap()),
        _ => ("cwebp", vec!["in.tiff", "-o", "out.webp"], std::fs::read(dir.join("grid.tiff")).unwrap()),
    };
    let name = if kind == "png-write" { "in.webp" } else if kind == "png-read" { "in.png" } else { "in.tiff" };
    let r = run_bin(&oracle_bin(tool), &args, &[(name, &input)], b"");
    let ok = r.code == Some(0) && !r.files.is_empty();
    println!("C tools support for {kind}: {ok}");
    m.lock().unwrap().insert(kind.to_string(), ok);
    ok
}

fn dims(data: &[u8]) -> (usize, usize) {
    let f = webp_oracle::get_features(data);
    if f[0] == 0 {
        (f[1] as usize, f[2] as usize)
    } else {
        (0, 0)
    }
}

fn is_huge(f: &RealFile) -> bool {
    real::area(&f.data) > HUGE
}

// ---------------------------------------------------------------------------------------------------------
// dwebp

fn dwebp_arg_sets(w: usize, h: usize, huge: bool, full: bool, fi: usize) -> Vec<Vec<String>> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let (w, h) = (w.max(1), h.max(1));
    let mut v = vec![
        s(&["-pam"]),
        s(&["-ppm"]),
        s(&["-bmp"]),
        s(&["-tiff"]),
        s(&["-pgm"]),
        s(&["-yuv"]),
        s(&["-png"]),
    ];
    if huge && !full {
        v.push(s(&["-pam", "-nofancy"]));
        return v;
    }
    v.extend([
        s(&["-alpha"]),
        s(&["-pam", "-nofancy"]),
        s(&["-ppm", "-nofilter"]),
        s(&["-bmp", "-flip"]),
        s(&["-tiff", "-flip", "-nofancy"]),
        s(&["-pam", "-dither", "80", "-alpha_dither"]),
        s(&["-ppm", "-nodither", "-mt", "-quiet"]),
        s(&["-pam", "-mt"]),
        s(&["-pgm", "-nofancy", "-flip"]),
        s(&["-yuv", "-nofilter", "-mt"]),
        s(&["-png", "-flip", "-nodither"]),
        s(&["-pam", "-crop", "1", "1", &(w / 2).max(1).to_string(), &(h / 2).max(1).to_string()]),
        s(&["-ppm", "-crop", "0", "0", "1", "1"]),
        s(&["-pam", "-crop", "3", "2", &(w.saturating_sub(4)).max(1).to_string(), &(h.saturating_sub(3)).max(1).to_string(), "-flip"]),
        s(&["-pam", "-resize", &(w / 2 + 1).to_string(), &(h / 2 + 1).to_string()]),
        s(&["-ppm", "-resize", &(w * 3 / 2 + 1).to_string(), &(h * 3 / 2 + 1).to_string()]),
        s(&["-pam", "-scale", "5", "0"]),
        s(&["-bmp", "-crop", "2", "2", &(w.saturating_sub(2)).max(1).to_string(), &(h.saturating_sub(2)).max(1).to_string(), "-resize", "7", "9"]),
        s(&["-pam", "-incremental"]),
        s(&["-ppm", "-incremental", "-nofancy", "-flip"]),
        s(&["-pam", "-pixel_format", "RGB_565"]),
        s(&["-pam", "-pixel_format", "RGBA_4444"]),
        s(&["-pam", "-pixel_format", "YUVA", "-external_memory", "1"]),
        s(&["-pam", "-pixel_format", "BGR", "-external_memory", "2", "-flip"]),
        s(&["-v", "-pam"]),
    ]);
    if !full {
        // fast subset: always the first 8 (formats), plus a rotating third of the rest
        let base = 8;
        let mut keep: Vec<Vec<String>> = v[..base].to_vec();
        keep.extend(v[base..].iter().enumerate().filter(|(i, _)| (i + fi).is_multiple_of(3)).map(|(_, a)| a.clone()));
        return keep;
    }
    v
}

static SKIPPED_PNG: AtomicUsize = AtomicUsize::new(0);

fn run_dwebp(files: &[RealFile], full: bool) {
    let c = Count::default();
    let skipped = &SKIPPED_PNG;
    par(files, |fi, f| {
        let (w, h) = dims(&f.data);
        for set in dwebp_arg_sets(w, h, is_huge(f), full, fi) {
            if set.iter().any(|a| a == "-png") && !c_supports("png-write") {
                skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let mut args: Vec<&str> = vec!["in.webp"];
            args.extend(set.iter().map(|s| s.as_str()));
            args.extend(["-o", "out.bin"]);
            c.case("dwebp", &args, &[("in.webp", &f.data)], b"");
        }
        if !is_huge(f) {
            // information only, stdin input, and the same through "-o -"
            c.case("dwebp", &["in.webp"], &[("in.webp", &f.data)], b"");
            c.case("dwebp", &["-", "-pam", "-o", "-"], &[], &f.data);
        }
    });
    println!("tools/dwebp: {} -png cases skipped (the C tools were built without libpng)", skipped.load(Ordering::Relaxed));
    c.finish("tools/dwebp (every output format and option)");
}

#[test]
fn real_corpus_dwebp() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_dwebp(&real::webp_files(), real::full());
}

#[test]
#[ignore]
fn real_corpus_dwebp_full() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_dwebp(&real::webp_files(), true);
}

/// Truncated and corrupted files through dwebp (statuses, messages, partial output with -incremental).
#[test]
fn real_corpus_dwebp_damaged() {
    if real::test_data_dir().is_none() {
        return;
    }
    let files = real::webp_files();
    let c = Count::default();
    let full = real::full();
    par(&files, |fi, f| {
        if real::area(&f.data) > 400_000 {
            return;
        }
        let mut rng = Rng(0xd0eb ^ (fi as u64 * 7919));
        let len = f.data.len();
        let ncut = if full { 16 } else { 3 };
        for k in 1..=ncut {
            let cut = len * k / (ncut + 1);
            for extra in [&["-pam"][..], &["-ppm", "-incremental"], &["-yuv", "-nofancy"]] {
                let mut args = vec!["in.webp"];
                args.extend_from_slice(extra);
                args.extend(["-o", "out.bin"]);
                c.case("dwebp", &args, &[("in.webp", &f.data[..cut])], b"");
            }
        }
        for k in 0..(if full { 12 } else { 3 }) {
            let mut d = f.data.clone();
            for _ in 0..1 + rng.range(3) {
                let i = rng.range(d.len() as u32) as usize;
                d[i] ^= 1 << rng.range(8);
            }
            let extra: &[&str] = if k % 2 == 0 { &["-pam"] } else { &["-ppm", "-incremental"] };
            let mut args = vec!["in.webp"];
            args.extend_from_slice(extra);
            args.extend(["-o", "out.bin"]);
            c.case("dwebp", &args, &[("in.webp", &d)], b"");
        }
    });
    c.finish("tools/dwebp (truncated + corrupted files)");
}

// ---- the corpus' own md5 list: libwebp_tests.md5 (outputs of the C dwebp with default options)

fn md5(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
        14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10,
        15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk.chunks(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f2.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0].iter().flat_map(|x| x.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

/// Every line of libwebp_tests.md5 is "<md5>  <file>.webp.<fmt>": decode with the Rust dwebp and with the C dwebp and
/// compare the md5 of the output file with the corpus' value (independent of our own oracle build).
#[test]
fn real_corpus_dwebp_md5_list() {
    let Some(dir) = real::test_data_dir() else { return };
    let list = std::fs::read_to_string(dir.join("libwebp_tests.md5")).unwrap();
    let entries: Vec<(String, String)> = list
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.to_string(), it.next()?.to_string()))
        })
        .collect();
    let rust_ok = AtomicUsize::new(0);
    let c_ok = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let bad = Mutex::new(Vec::new());
    let (mut ran_r, mut ran_c) = (0usize, 0usize);
    let _ = (&mut ran_r, &mut ran_c);
    par(&entries, |_, (sum, name)| {
        // "<file>.webp.<fmt>"
        let Some(p) = name.rfind('.') else { return };
        let (src, fmt) = (&name[..p], &name[p + 1..]);
        let Ok(data) = std::fs::read(dir.join(src)) else {
            skipped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let flag = format!("-{fmt}");
        for (is_rust, bin) in [(true, rust_bin("dwebp")), (false, oracle_bin("dwebp"))] {
            let r = run_bin(&bin, &["in.webp", &flag, "-o", "out.bin"], &[("in.webp", &data)], b"");
            let got = r.files.get("out.bin").map(|b| md5(b)).unwrap_or_default();
            if &got == sum {
                (if is_rust { &rust_ok } else { &c_ok }).fetch_add(1, Ordering::Relaxed);
            } else if is_rust {
                bad.lock().unwrap().push(format!("{name}: Rust dwebp md5 {got}, corpus {sum}"));
            } else {
                eprintln!("note: C dwebp md5 for {name} is {got}, corpus {sum}");
            }
        }
    });
    let bad = bad.lock().unwrap();
    println!(
        "REAL-CORPUS tools/dwebp vs libwebp_tests.md5: {} entries; Rust dwebp output md5 equals the corpus' md5 in {} \
         cases, C dwebp in {}; {} Rust mismatches; {} entries skipped (file missing)",
        entries.len(),
        rust_ok.load(Ordering::Relaxed),
        c_ok.load(Ordering::Relaxed),
        bad.len(),
        skipped.load(Ordering::Relaxed)
    );
    for b in bad.iter().take(10) {
        eprintln!("MISMATCH {b}");
    }
    assert!(bad.is_empty());
}

// ---------------------------------------------------------------------------------------------------------
// webpinfo, webp_quality

fn run_webpinfo(files: &[RealFile], full: bool) {
    let c = Count::default();
    par(files, |fi, f| {
        let sets: &[&[&str]] = &[&[], &["-diag"], &["-summary"], &["-bitstream_info"], &["-quiet"], &["-diag", "-summary", "-bitstream_info"]];
        for set in sets {
            let mut args: Vec<&str> = set.to_vec();
            args.push("in.webp");
            c.case("webpinfo", &args, &[("in.webp", &f.data)], b"");
        }
        let len = f.data.len();
        let mut rng = Rng(0x1f0 ^ (fi as u64 * 31));
        let nvar = if full { 24 } else { 4 };
        for k in 0..nvar {
            let d: Vec<u8> = if k % 2 == 0 {
                f.data[..(len * (k / 2 + 1) / (nvar / 2 + 1)).max(1)].to_vec()
            } else {
                let mut d = f.data.clone();
                for _ in 0..1 + rng.range(3) {
                    let i = rng.range(d.len().min(200) as u32) as usize;
                    d[i] ^= 1 << rng.range(8);
                }
                d
            };
            c.case("webpinfo", &["-diag", "-bitstream_info", "in.webp"], &[("in.webp", &d)], b"");
        }
        c.case("webp_quality", &["in.webp"], &[("in.webp", &f.data)], b"");
        c.case("webp_quality", &["-quiet", "in.webp"], &[("in.webp", &f.data)], b"");
    });
    c.finish("tools/webpinfo + webp_quality");
}

#[test]
fn real_corpus_webpinfo() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_webpinfo(&real::webp_files(), real::full());
}

#[test]
#[ignore]
fn real_corpus_webpinfo_full() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_webpinfo(&real::webp_files(), true);
}

// ---------------------------------------------------------------------------------------------------------
// webpmux

fn run_webpmux(files: &[RealFile], full: bool) {
    let c = Count::default();
    // stills: info / get / strip / set / frame extraction on every file
    par(files, |_, f| {
        if is_huge(f) {
            return;
        }
        let meta = b"0123456789abcdef".to_vec();
        let ins: Vec<(&str, &[u8])> = vec![("in.webp", &f.data), ("m.bin", &meta)];
        c.case("webpmux", &["-info", "in.webp"], &ins, b"");
        for kind in ["icc", "exif", "xmp"] {
            c.case("webpmux", &["-get", kind, "in.webp", "-o", "o.bin"], &ins, b"");
            c.case("webpmux", &["-strip", kind, "in.webp", "-o", "o.webp"], &ins, b"");
            c.case("webpmux", &["-set", kind, "m.bin", "in.webp", "-o", "o.webp"], &ins, b"");
        }
        c.case("webpmux", &["-get", "frame", "1", "in.webp", "-o", "o.webp"], &ins, b"");
        c.case("webpmux", &["-get", "frame", "2", "in.webp", "-o", "o.webp"], &ins, b"");
        c.case("webpmux", &["-set", "loop", "3", "in.webp", "-o", "o.webp"], &ins, b"");
        c.case("webpmux", &["-duration", "40", "in.webp", "-o", "o.webp"], &ins, b"");
        c.case("webpmux", &["-frame", "in.webp", "+25+2+4+1+b", "-loop", "2", "-bgcolor", "255,10,20,30", "-o", "o.webp"], &ins, b"");
        c.case("webpmux", &["-frame", "in.webp", "+0", "-frame", "in.webp", "+10+0+0+0-b", "-o", "o.webp"], &ins, b"");
    });
    // animations assembled from real frames, then every read/edit operation on them
    let pool: Vec<&RealFile> = files
        .iter()
        .filter(|f| {
            let a = real::area(&f.data);
            a > 0 && a <= 60_000
        })
        .collect();
    let n = if full { 400 } else { 40 };
    let anims: Vec<usize> = (0..n).collect();
    par(&anims, |i, _| {
        let mut rng = Rng(0xa17 + i as u64 * 977);
        let nframes = 1 + rng.range(6) as usize;
        let picks: Vec<&RealFile> = (0..nframes).map(|_| pool[rng.range(pool.len() as u32) as usize]).collect();
        let specs: Vec<String> = picks
            .iter()
            .map(|_| {
                format!(
                    "+{}+{}+{}+{}+{}",
                    rng.range(300),
                    2 * rng.range(20),
                    2 * rng.range(20),
                    rng.range(2),
                    ["b", "-b"][rng.range(2) as usize]
                )
            })
            .collect();
        let names: Vec<String> = (0..nframes).map(|k| format!("f{k}.webp")).collect();
        let mut args: Vec<String> = Vec::new();
        for (nm, sp) in names.iter().zip(&specs) {
            args.extend([ "-frame".to_string(), nm.clone(), sp.clone()]);
        }
        args.extend(["-loop".into(), format!("{}", rng.range(5)), "-bgcolor".into(), "10,20,30,255".into(), "-o".into(), "anim.webp".into()]);
        let ins: Vec<(&str, &[u8])> = names.iter().zip(&picks).map(|(n, f)| (n.as_str(), f.data.as_slice())).collect();
        let argv: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        c.case("webpmux", &argv, &ins, b"");
        // the C tool's own result is the input of the read/edit operations on both
        let built = common::run_bin(&common::oracle_bin("webpmux"), &argv, &ins, b"");
        let Some(anim) = built.files.get("anim.webp") else { return };
        let meta = vec![7u8; 10];
        let rd: Vec<(&str, &[u8])> = vec![("a.webp", anim), ("m.bin", &meta)];
        c.case("webpmux", &["-info", "a.webp"], &rd, b"");
        for kind in ["icc", "exif", "xmp"] {
            c.case("webpmux", &["-set", kind, "m.bin", "a.webp", "-o", "o.webp"], &rd, b"");
            c.case("webpmux", &["-strip", kind, "a.webp", "-o", "o.webp"], &rd, b"");
        }
        for nth in 1..=nframes + 1 {
            let nn = nth.to_string();
            c.case("webpmux", &["-get", "frame", &nn, "a.webp", "-o", "o.webp"], &rd, b"");
            c.case("webpmux", &["-duration", &format!("55,{nn}"), "a.webp", "-o", "o.webp"], &rd, b"");
        }
        c.case("webpmux", &["-set", "loop", "9", "a.webp", "-o", "o.webp"], &rd, b"");
        c.case("webpmux", &["-set", "bgcolor", "1,2,3,4", "a.webp", "-o", "o.webp"], &rd, b"");
        c.case("webpmux", &["-duration", "20", "a.webp", "-o", "o.webp"], &rd, b"");
        c.case("webpmux", &["-duration", "30,2,3", "a.webp", "-o", "o.webp"], &rd, b"");
        // damaged animated input
        let cut = anim.len() * 2 / 3;
        c.case("webpmux", &["-info", "t.webp"], &[("t.webp", &anim[..cut])], b"");
    });
    c.finish("tools/webpmux (stills and assembled animations)");
}

#[test]
fn real_corpus_webpmux() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_webpmux(&real::webp_files(), real::full());
}

#[test]
#[ignore]
fn real_corpus_webpmux_full() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_webpmux(&real::webp_files(), true);
}

// ---------------------------------------------------------------------------------------------------------
// cwebp

fn cwebp_arg_sets() -> Vec<Vec<&'static str>> {
    let mut v: Vec<Vec<&'static str>> = vec![vec![]];
    for q in ["0", "25", "50", "90", "100"] {
        v.push(vec!["-q", q]);
    }
    for m in ["0", "1", "2", "3", "5", "6"] {
        v.push(vec!["-q", "50", "-m", m]);
    }
    v.push(vec!["-lossless"]);
    for z in ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
        v.push(vec!["-z", z]);
    }
    v.push(vec!["-lossless", "-q", "30", "-m", "2"]);
    for nl in ["0", "40", "60", "100"] {
        v.push(vec!["-near_lossless", nl]);
    }
    v.push(vec!["-exact", "-lossless"]);
    v.push(vec!["-exact"]);
    for aq in ["0", "50", "100"] {
        v.push(vec!["-alpha_q", aq]);
    }
    v.push(vec!["-alpha_method", "0"]);
    v.push(vec!["-alpha_method", "1", "-alpha_q", "60"]);
    for af in ["none", "fast", "best"] {
        v.push(vec!["-alpha_filter", af]);
    }
    v.push(vec!["-noalpha"]);
    v.push(vec!["-alpha_cleanup"]);
    v.push(vec!["-blend_alpha", "0xff8040"]);
    v.push(vec!["-sharp_yuv"]);
    v.push(vec!["-sharp_yuv", "-q", "90", "-m", "6"]);
    v.push(vec!["-segments", "1"]);
    v.push(vec!["-segments", "4", "-sns", "100"]);
    v.push(vec!["-sns", "0"]);
    v.push(vec!["-f", "0"]);
    v.push(vec!["-f", "100", "-sharpness", "5"]);
    v.push(vec!["-strong"]);
    v.push(vec!["-nostrong"]);
    v.push(vec!["-af"]);
    v.push(vec!["-partition_limit", "50"]);
    v.push(vec!["-partitions", "2"]);
    v.push(vec!["-pass", "6", "-m", "5"]);
    v.push(vec!["-size", "3000"]);
    v.push(vec!["-psnr", "38"]);
    v.push(vec!["-jpeg_like"]);
    v.push(vec!["-qrange", "20", "60"]);
    v.push(vec!["-low_memory"]);
    v.push(vec!["-mt"]);
    v.push(vec!["-mt", "-lossless", "-z", "9"]);
    for pre in ["photo", "picture", "drawing", "icon", "text", "default"] {
        v.push(vec!["-preset", pre]);
    }
    for hint in ["photo", "picture", "graph"] {
        v.push(vec!["-hint", hint, "-lossless"]);
    }
    v.push(vec!["-crop", "1", "1", "30", "20"]);
    v.push(vec!["-resize", "40", "30"]);
    v.push(vec!["-resize", "33", "0", "-lossless"]);
    v.push(vec!["-crop", "2", "2", "60", "50", "-resize", "20", "20"]);
    v.push(vec!["-metadata", "all"]);
    v.push(vec!["-print_psnr"]);
    v.push(vec!["-print_ssim", "-print_lsim"]);
    v.push(vec!["-v"]);
    v.push(vec!["-v", "-lossless"]);
    v.push(vec!["-short"]);
    v.push(vec!["-map", "3"]);
    v.push(vec!["-d", "dump.pgm"]);
    v
}

fn run_cwebp(files: &[RealFile], full: bool) {
    let c = Count::default();
    let sets = cwebp_arg_sets();
    let pnm_like = real::files(&["pam", "ppm", "pgm", "bmp", "png", "tiff"]);
    // 1. every .webp as input (cwebp reads WebP), option sets rotating (fast) or all (full)
    par(files, |fi, f| {
        let huge = is_huge(f);
        if huge && !full {
            return;
        }
        let area = real::area(&f.data);
        for (si, set) in sets.iter().enumerate() {
            let take = if huge {
                si == 0 || si == 14
            } else if full {
                area <= 300_000 || si % 7 == 0
            } else {
                si == 0 || (si + fi) % 11 == 0
            };
            if !take {
                continue;
            }
            let mut args: Vec<&str> = set.clone();
            args.extend(["in.webp", "-o", "out.webp"]);
            c.case("cwebp", &args, &[("in.webp", &f.data)], b"");
        }
    });
    // 2. the corpus' PAM/PPM/PGM/BMP/PNG/TIFF test pictures
    par(&pnm_like, |fi, f| {
        let ext = f.name.rsplit('.').next().unwrap_or("");
        if (ext == "png" && !c_supports("png-read")) || (ext == "tiff" && !c_supports("tiff-read")) {
            println!("skipped {}: the C cwebp was built without that reader", f.name);
            return;
        }
        for (si, set) in sets.iter().enumerate() {
            if !(full || si == 0 || si == 14 || (si + fi) % 9 == 0) {
                continue;
            }
            let mut args: Vec<&str> = set.clone();
            args.extend([f.name.as_str(), "-o", "out.webp"]);
            c.case("cwebp", &args, &[(f.name.as_str(), &f.data)], b"");
        }
    });
    c.finish("tools/cwebp (real images, option matrix)");
}

#[test]
fn real_corpus_cwebp() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_cwebp(&real::webp_files(), real::full());
}

#[test]
#[ignore]
fn real_corpus_cwebp_full() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_cwebp(&real::webp_files(), true);
}

// ---------------------------------------------------------------------------------------------------------
// img2webp: animations of real frames

fn run_img2webp(files: &[RealFile], full: bool) {
    let c = Count::default();
    // groups of same-size frames
    let mut groups: std::collections::BTreeMap<(usize, usize), Vec<&RealFile>> = Default::default();
    for f in files {
        let (w, h) = dims(&f.data);
        if w * h > 0 && w * h <= 200_000 {
            groups.entry((w, h)).or_default().push(f);
        }
    }
    let groups: Vec<(Vec<&RealFile>, usize)> =
        groups.into_values().filter(|g| g.len() >= 2).enumerate().map(|(i, g)| (g, i)).collect();
    let opts: Vec<Vec<&str>> = vec![
        vec![],
        vec!["-lossy"],
        vec!["-lossless"],
        vec!["-lossy", "-q", "40", "-m", "6"],
        vec!["-min_size"],
        vec!["-kmax", "0"],
        vec!["-kmin", "1", "-kmax", "2"],
        vec!["-mixed"],
        vec!["-near_lossless", "60"],
        vec!["-sharp_yuv", "-lossy"],
        vec!["-d", "17", "-loop", "3"],
        vec!["-v"],
    ];
    par(&groups, |_, (g, gi)| {
        for (oi, o) in opts.iter().enumerate() {
            if !full && (oi + gi) % 3 != 0 && oi != 0 {
                continue;
            }
            let n = g.len().min(5);
            let names: Vec<String> = (0..n).map(|k| format!("f{k}.webp")).collect();
            let mut args: Vec<&str> = o.clone();
            args.extend(names.iter().map(|s| s.as_str()));
            args.extend(["-o", "out.webp"]);
            let ins: Vec<(&str, &[u8])> = names.iter().zip(g.iter()).map(|(nm, f)| (nm.as_str(), f.data.as_slice())).collect();
            c.case("img2webp", &args, &ins, b"");
        }
    });
    // frames of different sizes (the tool's error path) and single frames
    if files.len() > 3 {
        let a = &files[0];
        let b = files.iter().find(|f| dims(&f.data) != dims(&a.data) && real::area(&f.data) < 100_000);
        if let Some(b) = b {
            c.case("img2webp", &["a.webp", "b.webp", "-o", "out.webp"], &[("a.webp", &a.data), ("b.webp", &b.data)], b"");
        }
    }
    c.finish("tools/img2webp (animations of real frames)");
}

#[test]
fn real_corpus_img2webp() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_img2webp(&real::webp_files(), real::full());
}

#[test]
#[ignore]
fn real_corpus_img2webp_full() {
    if real::test_data_dir().is_none() {
        return;
    }
    run_img2webp(&real::webp_files(), true);
}

#[allow(dead_code)]
fn _keep(_: Arc<()>) {}
