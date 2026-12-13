// Shared harness of the webp-tools differential tests: builds the ORIGINAL C tools with CMake and runs a
// Rust tool and its C counterpart on identical inputs in separate scratch directories.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

pub struct Run {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Directory holding the C binaries (`cwebp`, `dwebp`, `webpinfo`, `webpmux`): `$WEBP_ORACLE_TOOLS`, or a CMake
/// build of `oracle/libwebp` made on first use.
pub fn oracle_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(d) = std::env::var("WEBP_ORACLE_TOOLS") {
            return PathBuf::from(d);
        }
        let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("oracle-tools-build");
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../oracle/libwebp");
        let build = tmp.join("build");
        if !build.join("webpmux").exists()
            || !build.join("get_disto").exists()
            || !build.join("img2webp").exists()
        {
            std::fs::create_dir_all(&build).unwrap();
            let st = Command::new("cmake")
                .arg("-S")
                .arg(&src)
                .arg("-B")
                .arg(&build)
                .args([
                    "-DCMAKE_BUILD_TYPE=Release",
                    "-DWEBP_BUILD_CWEBP=ON",
                    "-DWEBP_BUILD_DWEBP=ON",
                    "-DWEBP_BUILD_WEBPINFO=ON",
                    "-DWEBP_BUILD_WEBPMUX=ON",
                    "-DWEBP_BUILD_ANIM_UTILS=OFF",
                    "-DWEBP_BUILD_GIF2WEBP=OFF",
                    "-DWEBP_BUILD_IMG2WEBP=ON",
                    "-DWEBP_BUILD_VWEBP=OFF",
                    "-DWEBP_BUILD_EXTRAS=ON",
                    "-DBUILD_SHARED_LIBS=OFF",
                ])
                .stdout(Stdio::null())
                .status()
                .expect("cmake not found");
            assert!(st.success(), "cmake configure failed");
            let st = Command::new("cmake")
                .arg("--build")
                .arg(&build)
                .args([
                    "-j8",
                    "--target",
                    "cwebp",
                    "dwebp",
                    "webpinfo",
                    "webpmux",
                    "img2webp",
                    "webp_quality",
                    "get_disto",
                ])
                .stdout(Stdio::null())
                .status()
                .unwrap();
            assert!(st.success(), "cmake build failed");
        }
        build
    })
}

pub fn oracle_bin(tool: &str) -> PathBuf {
    oracle_dir().join(tool)
}

pub fn rust_bin(tool: &str) -> PathBuf {
    PathBuf::from(match tool {
        "cwebp" => env!("CARGO_BIN_EXE_cwebp"),
        "dwebp" => env!("CARGO_BIN_EXE_dwebp"),
        "webpinfo" => env!("CARGO_BIN_EXE_webpinfo"),
        "webpmux" => env!("CARGO_BIN_EXE_webpmux"),
        "img2webp" => env!("CARGO_BIN_EXE_img2webp"),
        "webp_quality" => env!("CARGO_BIN_EXE_webp_quality"),
        "get_disto" => env!("CARGO_BIN_EXE_get_disto"),
        _ => panic!("unknown tool {tool}"),
    })
}

fn scratch() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "run-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn collect(dir: &Path, base: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect(&p, base, out);
        } else {
            out.insert(
                p.strip_prefix(base).unwrap().to_string_lossy().into_owned(),
                std::fs::read(&p).unwrap(),
            );
        }
    }
}

/// Runs `bin` with `args` in a fresh directory containing `inputs`; returns everything observable.
pub fn run_bin(bin: &Path, args: &[&str], inputs: &[(&str, &[u8])], stdin: &[u8]) -> Run {
    let dir = scratch();
    for (n, d) in inputs {
        if let Some(p) = Path::new(n).parent() {
            std::fs::create_dir_all(dir.join(p)).unwrap();
        }
        std::fs::write(dir.join(n), d).unwrap();
    }
    let mut child = Command::new(bin)
        .args(args)
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut si = child.stdin.take().unwrap();
    let data = stdin.to_vec();
    let t = std::thread::spawn(move || {
        let _ = si.write_all(&data);
    });
    let o = child.wait_with_output().unwrap();
    let _ = t.join();
    let mut files = BTreeMap::new();
    collect(&dir, &dir, &mut files);
    for (n, d) in inputs {
        if files.get(*n).map(|v| v.as_slice()) == Some(*d) {
            files.remove(*n);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Run {
        code: o.status.code(),
        stdout: o.stdout,
        stderr: o.stderr,
        files,
    }
}

/// Removes the values that legitimately differ between runs: timings.
fn normalise(b: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(b);
    let mut out = String::new();
    for l in s.split_inclusive('\n') {
        if l.starts_with("Time to ") {
            let p = l.find(':').unwrap();
            out.push_str(&l[..p]);
            out.push_str(": T\n");
        } else if l.starts_with("  WebP, ") {
            // `Supported input formats` depends on the libraries the C tools were built with.
            out.push_str("  FORMATS\n");
        } else {
            out.push_str(l);
        }
    }
    out.into_bytes()
}

fn show(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    if s.len() > 600 {
        format!("{}...({} bytes)", &s[..600], s.len())
    } else {
        s.into_owned()
    }
}

/// Runs the tool both ways and returns a description of the first difference.
pub fn diff_case(
    tool: &str,
    args: &[&str],
    inputs: &[(&str, &[u8])],
    stdin: &[u8],
) -> Result<(), String> {
    let o = run_bin(&oracle_bin(tool), args, inputs, stdin);
    let r = run_bin(&rust_bin(tool), args, inputs, stdin);
    let ctx = format!("{tool} {args:?}");
    if o.code != r.code {
        return Err(format!(
            "{ctx}: exit code C={:?} Rust={:?}\nC stderr: {}\nRust stderr: {}",
            o.code,
            r.code,
            show(&o.stderr),
            show(&r.stderr)
        ));
    }
    if normalise(&o.stdout) != normalise(&r.stdout) {
        return Err(format!(
            "{ctx}: stdout differs\nC:\n{}\nRust:\n{}",
            show(&normalise(&o.stdout)),
            show(&normalise(&r.stdout))
        ));
    }
    if normalise(&o.stderr) != normalise(&r.stderr) {
        return Err(format!(
            "{ctx}: stderr differs\nC:\n{}\nRust:\n{}",
            show(&normalise(&o.stderr)),
            show(&normalise(&r.stderr))
        ));
    }
    if o.files.keys().ne(r.files.keys()) {
        return Err(format!(
            "{ctx}: output files differ: C={:?} Rust={:?}",
            o.files.keys().collect::<Vec<_>>(),
            r.files.keys().collect::<Vec<_>>()
        ));
    }
    for (k, v) in &o.files {
        if r.files[k] != *v {
            return Err(format!(
                "{ctx}: output file {k} differs ({} vs {} bytes)",
                v.len(),
                r.files[k].len()
            ));
        }
    }
    Ok(())
}

/// Counts and reports a batch of differential cases.
pub struct Batch {
    pub name: &'static str,
    pub matched: usize,
    pub failures: Vec<String>,
}

impl Batch {
    pub fn new(name: &'static str) -> Self {
        Batch {
            name,
            matched: 0,
            failures: Vec::new(),
        }
    }
    pub fn case(&mut self, tool: &str, args: &[&str], inputs: &[(&str, &[u8])], stdin: &[u8]) {
        match diff_case(tool, args, inputs, stdin) {
            Ok(()) => self.matched += 1,
            Err(e) => self.failures.push(e),
        }
    }
    pub fn finish(self) {
        eprintln!(
            "{}: {} differential cases matched, {} differed",
            self.name,
            self.matched,
            self.failures.len()
        );
        if !self.failures.is_empty() {
            for f in self.failures.iter().take(8) {
                eprintln!("---\n{f}");
            }
            panic!(
                "{}: {} of {} cases differ",
                self.name,
                self.failures.len(),
                self.failures.len() + self.matched
            );
        }
    }
}

// ---- Input generators.

pub fn ppm(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut v = format!("P6\n{w} {h}\n255\n").into_bytes();
    for p in rgba.chunks(4) {
        v.extend_from_slice(&p[..3]);
    }
    v
}

pub fn pam(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut v =
        format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n")
            .into_bytes();
    v.extend_from_slice(rgba);
    v
}

pub fn pgm(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut v = format!("P5\n{w} {h}\n255\n").into_bytes();
    for p in rgba.chunks(4) {
        v.push(p[1]);
    }
    v
}
