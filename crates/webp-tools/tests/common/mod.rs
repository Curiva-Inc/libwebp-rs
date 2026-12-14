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

pub mod gifgen;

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

/// Directory holding the C `cwebp` and `dwebp` built with the pinned libpng 1.6.59 + zlib 1.3.1 (static; both are
/// CMake-built from `third_party/`, see `cargo xtask fetch-zlib-png`), or `$WEBP_ORACLE_PNG_TOOLS`.
pub fn oracle_png_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(d) = std::env::var("WEBP_ORACLE_PNG_TOOLS") {
            return PathBuf::from(d);
        }
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let tp = repo.join("third_party");
        for (d, f) in [("zlib", "deflate.c"), ("libpng", "png.c")] {
            assert!(
                tp.join(d).join(f).exists(),
                "third_party/{d} missing: run `cargo xtask fetch-zlib-png`"
            );
        }
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("oracle-png-tools");
        let prefix = root.join("prefix");
        let build = root.join("build");
        if !build.join("cwebp").exists() || !build.join("dwebp").exists() {
            std::fs::create_dir_all(&root).unwrap();
            if !prefix.join("lib/libpng.a").exists() {
                let zb = root.join("zbuild");
                run_ok(
                    Command::new("cmake")
                        .arg("-S")
                        .arg(tp.join("zlib"))
                        .arg("-B")
                        .arg(&zb)
                        .arg("-DCMAKE_BUILD_TYPE=Release")
                        .arg(format!("-DCMAKE_INSTALL_PREFIX={}", prefix.display()))
                        .arg("-DZLIB_BUILD_EXAMPLES=OFF"),
                    "cmake configure (zlib)",
                );
                run_ok(
                    Command::new("cmake")
                        .arg("--build")
                        .arg(&zb)
                        .args(["-j4", "--target", "install"]),
                    "cmake build (zlib)",
                );
                let pb = root.join("pbuild");
                run_ok(
                    Command::new("cmake")
                        .arg("-S")
                        .arg(tp.join("libpng"))
                        .arg("-B")
                        .arg(&pb)
                        .args([
                            "-DCMAKE_BUILD_TYPE=Release",
                            "-DPNG_SHARED=OFF",
                            "-DPNG_STATIC=ON",
                            "-DPNG_TESTS=OFF",
                            "-DPNG_TOOLS=OFF",
                            "-DPNG_FRAMEWORK=OFF",
                            "-DPNG_HARDWARE_OPTIMIZATIONS=OFF",
                            "-DZLIB_USE_STATIC_LIBS=ON",
                        ])
                        .arg(format!("-DCMAKE_INSTALL_PREFIX={}", prefix.display()))
                        .arg(format!("-DCMAKE_PREFIX_PATH={}", prefix.display())),
                    "cmake configure (libpng)",
                );
                run_ok(
                    Command::new("cmake")
                        .arg("--build")
                        .arg(&pb)
                        .args(["-j4", "--target", "install"]),
                    "cmake build (libpng)",
                );
            }
            std::fs::create_dir_all(&build).unwrap();
            run_ok(
                Command::new("cmake")
                    .arg("-S")
                    .arg(repo.join("oracle/libwebp"))
                    .arg("-B")
                    .arg(&build)
                    .args([
                        "-DCMAKE_BUILD_TYPE=Release",
                        "-DZLIB_USE_STATIC_LIBS=ON",
                        "-DWEBP_BUILD_CWEBP=ON",
                        "-DWEBP_BUILD_DWEBP=ON",
                        "-DWEBP_BUILD_WEBPINFO=OFF",
                        "-DWEBP_BUILD_WEBPMUX=OFF",
                        "-DWEBP_BUILD_ANIM_UTILS=OFF",
                        "-DWEBP_BUILD_GIF2WEBP=OFF",
                        "-DWEBP_BUILD_IMG2WEBP=OFF",
                        "-DWEBP_BUILD_VWEBP=OFF",
                        "-DWEBP_BUILD_EXTRAS=OFF",
                        "-DBUILD_SHARED_LIBS=OFF",
                    ])
                    .arg(format!("-DCMAKE_PREFIX_PATH={}", prefix.display())),
                "cmake configure (png tools)",
            );
            let cache = std::fs::read_to_string(build.join("CMakeCache.txt")).unwrap();
            assert!(
                cache.contains("PNG_LIBRARY") && !cache.contains("PNG_LIBRARY-NOTFOUND"),
                "libpng was not found by the libwebp build"
            );
            run_ok(
                Command::new("cmake")
                    .arg("--build")
                    .arg(&build)
                    .args(["-j4", "--target", "cwebp", "dwebp"]),
                "cmake build (png tools)",
            );
        }
        build
    })
}

pub fn oracle_bin(tool: &str) -> PathBuf {
    match tool {
        "gif2webp" | "anim_dump" | "anim_diff" => oracle_gif_dir().join(tool),
        _ => oracle_dir().join(tool),
    }
}

const GIFLIB_SHA256: &str = "be7ffbd057cadebe2aa144542fd90c6838c6a083b5e8a9048b8ee3b66b29d5fb";
const GIFLIB_URL: &str =
    "https://sourceforge.net/projects/giflib/files/giflib-5.2.2.tar.gz/download";

fn run_ok(cmd: &mut Command, what: &str) {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("{what}: cannot run: {e}"));
    assert!(
        out.status.success(),
        "{what} failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Prefix (`include/gif_lib.h`, `lib/libgif.a`) of the ORIGINAL giflib 5.2.2, built from source with `cc`.
/// The source comes from `$GIFLIB_SRC` (a directory with the 5.2.2 sources) or from the SourceForge release
/// tarball (sha256-checked), downloaded with `curl` on first use. The host has no system giflib headers.
pub fn giflib_prefix() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("giflib-oracle");
        let prefix = root.join("prefix");
        if prefix.join("lib/libgif.a").exists() {
            return prefix;
        }
        std::fs::create_dir_all(&root).unwrap();
        let src = match std::env::var("GIFLIB_SRC") {
            Ok(d) => PathBuf::from(d),
            Err(_) => {
                let tgz = root.join("giflib-5.2.2.tar.gz");
                run_ok(
                    Command::new("curl")
                        .args(["-sSL", "--fail", "-m", "300", "-o"])
                        .arg(&tgz)
                        .arg(GIFLIB_URL),
                    "downloading giflib-5.2.2.tar.gz",
                );
                let sum = Command::new("sha256sum").arg(&tgz).output().unwrap();
                let sum = String::from_utf8_lossy(&sum.stdout).to_string();
                assert!(
                    sum.starts_with(GIFLIB_SHA256),
                    "giflib tarball checksum mismatch: {sum}"
                );
                run_ok(
                    Command::new("tar")
                        .arg("xzf")
                        .arg(&tgz)
                        .arg("-C")
                        .arg(&root),
                    "unpacking giflib",
                );
                root.join("giflib-5.2.2")
            }
        };
        let obj = root.join("obj");
        std::fs::create_dir_all(&obj).unwrap();
        std::fs::create_dir_all(prefix.join("include")).unwrap();
        std::fs::create_dir_all(prefix.join("lib")).unwrap();
        std::fs::copy(src.join("gif_lib.h"), prefix.join("include/gif_lib.h")).unwrap();
        let mut objs = Vec::new();
        for f in [
            "dgif_lib",
            "egif_lib",
            "gifalloc",
            "gif_err",
            "gif_font",
            "gif_hash",
            "openbsd-reallocarray",
        ] {
            let o = obj.join(format!("{f}.o"));
            run_ok(
                Command::new("cc")
                    .args(["-O2", "-fPIC", "-c"])
                    .arg(src.join(format!("{f}.c")))
                    .arg("-I")
                    .arg(&src)
                    .arg("-o")
                    .arg(&o),
                &format!("compiling {f}.c"),
            );
            objs.push(o);
        }
        let lib = prefix.join("lib/libgif.a");
        let _ = std::fs::remove_file(&lib);
        run_ok(Command::new("ar").arg("rcs").arg(&lib).args(&objs), "ar");
        prefix
    })
}

/// Directory holding the C `gif2webp`, `anim_dump` and `anim_diff` (CMake build of `oracle/libwebp` against the
/// giflib above, scalar C only) or `$WEBP_ORACLE_GIF_TOOLS`.
pub fn oracle_gif_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(d) = std::env::var("WEBP_ORACLE_GIF_TOOLS") {
            return PathBuf::from(d);
        }
        let prefix = giflib_prefix();
        let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("oracle-gif-tools-build");
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../oracle/libwebp");
        let build = tmp.join("build");
        if !build.join("gif2webp").exists()
            || !build.join("anim_dump").exists()
            || !build.join("anim_diff").exists()
        {
            std::fs::create_dir_all(&build).unwrap();
            run_ok(
                Command::new("cmake")
                    .arg("-S")
                    .arg(&src)
                    .arg("-B")
                    .arg(&build)
                    .args([
                        "-DCMAKE_BUILD_TYPE=Release",
                        "-DWEBP_ENABLE_SIMD=OFF",
                        "-DWEBP_BUILD_CWEBP=OFF",
                        "-DWEBP_BUILD_DWEBP=OFF",
                        "-DWEBP_BUILD_WEBPINFO=OFF",
                        "-DWEBP_BUILD_WEBPMUX=ON",
                        "-DWEBP_BUILD_ANIM_UTILS=ON",
                        "-DWEBP_BUILD_GIF2WEBP=ON",
                        "-DWEBP_BUILD_IMG2WEBP=OFF",
                        "-DWEBP_BUILD_VWEBP=OFF",
                        "-DWEBP_BUILD_EXTRAS=OFF",
                        "-DBUILD_SHARED_LIBS=OFF",
                    ])
                    .arg(format!(
                        "-DGIF_INCLUDE_DIR={}",
                        prefix.join("include").display()
                    ))
                    .arg(format!(
                        "-DGIF_LIBRARY={}",
                        prefix.join("lib/libgif.a").display()
                    )),
                "cmake configure (gif tools)",
            );
            run_ok(
                Command::new("cmake").arg("--build").arg(&build).args([
                    "-j8",
                    "--target",
                    "gif2webp",
                    "anim_dump",
                    "anim_diff",
                ]),
                "cmake build (gif tools)",
            );
        }
        build
    })
}

/// Prefix (`include/jpeglib.h`, `lib/libjpeg.a`) of the ORIGINAL libjpeg-turbo from `third_party/libjpeg-turbo`
/// (fetched by `cargo xtask fetch-libjpeg`), built with CMake as the libjpeg 6.2 API, SIMD off, no FMA contraction:
/// the same configuration as `crates/libjpeg-oracle`.
pub fn libjpeg_prefix() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("libjpeg-oracle");
        let prefix = root.join("prefix");
        if prefix.join("lib/libjpeg.a").exists() {
            return prefix;
        }
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libjpeg-turbo");
        assert!(
            src.join("CMakeLists.txt").exists(),
            "run `cargo xtask fetch-libjpeg` first"
        );
        let build = root.join("build");
        std::fs::create_dir_all(&build).unwrap();
        run_ok(
            Command::new("cmake")
                .arg("-S")
                .arg(&src)
                .arg("-B")
                .arg(&build)
                .args([
                    "-DCMAKE_BUILD_TYPE=Release",
                    "-DCMAKE_C_FLAGS=-ffp-contract=off",
                    "-DWITH_SIMD=0",
                    "-DENABLE_SHARED=0",
                    "-DENABLE_STATIC=1",
                    "-DWITH_TURBOJPEG=0",
                    "-DWITH_JAVA=0",
                    "-DWITH_TOOLS=0",
                    "-DWITH_TESTS=0",
                ])
                .arg(format!("-DCMAKE_INSTALL_PREFIX={}", prefix.display())),
            "cmake configure (libjpeg-turbo)",
        );
        run_ok(
            Command::new("cmake")
                .arg("--build")
                .arg(&build)
                .args(["-j4", "--target", "install"]),
            "cmake build (libjpeg-turbo)",
        );
        prefix
    })
}

/// Directory holding the C `cwebp` built against the pinned libjpeg-turbo above (scalar libwebp), or
/// `$WEBP_ORACLE_JPEG_TOOLS`.
pub fn oracle_jpeg_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(d) = std::env::var("WEBP_ORACLE_JPEG_TOOLS") {
            return PathBuf::from(d);
        }
        let prefix = libjpeg_prefix();
        let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("oracle-jpeg-tools-build");
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../oracle/libwebp");
        let build = tmp.join("build");
        if !build.join("cwebp").exists() {
            std::fs::create_dir_all(&build).unwrap();
            run_ok(
                Command::new("cmake")
                    .arg("-S")
                    .arg(&src)
                    .arg("-B")
                    .arg(&build)
                    .args([
                        "-DCMAKE_BUILD_TYPE=Release",
                        "-DWEBP_ENABLE_SIMD=OFF",
                        "-DWEBP_BUILD_CWEBP=ON",
                        "-DWEBP_BUILD_DWEBP=OFF",
                        "-DWEBP_BUILD_WEBPINFO=OFF",
                        "-DWEBP_BUILD_WEBPMUX=OFF",
                        "-DWEBP_BUILD_ANIM_UTILS=OFF",
                        "-DWEBP_BUILD_GIF2WEBP=OFF",
                        "-DWEBP_BUILD_IMG2WEBP=OFF",
                        "-DWEBP_BUILD_VWEBP=OFF",
                        "-DWEBP_BUILD_EXTRAS=OFF",
                        "-DBUILD_SHARED_LIBS=OFF",
                    ])
                    .arg(format!(
                        "-DJPEG_INCLUDE_DIR={}",
                        prefix.join("include").display()
                    ))
                    .arg(format!(
                        "-DJPEG_LIBRARY={}",
                        prefix.join("lib/libjpeg.a").display()
                    )),
                "cmake configure (cwebp with pinned libjpeg)",
            );
            run_ok(
                Command::new("cmake")
                    .arg("--build")
                    .arg(&build)
                    .args(["-j4", "--target", "cwebp"]),
                "cmake build (cwebp with pinned libjpeg)",
            );
        }
        build
    })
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
        "gif2webp" => env!("CARGO_BIN_EXE_gif2webp"),
        "anim_dump" => env!("CARGO_BIN_EXE_anim_dump"),
        "anim_diff" => env!("CARGO_BIN_EXE_anim_diff"),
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
        } else if l.contains(".c:") && l.contains(" /") {
            // libtiff messages carry `__FILE__:__LINE__`; the C build records an absolute source path, the port the
            // bare file name. Only the directory part is dropped; the line number stays compared.
            for tok in l.split_inclusive(' ') {
                if tok.starts_with('/') && tok.contains(".c:") {
                    out.push_str(tok.rsplit('/').next().unwrap_or(tok));
                } else {
                    out.push_str(tok);
                }
            }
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

thread_local! {
    /// Whether the C tool exited with status 0 in the last [`diff_case_with`] call on this thread.
    static LAST_C_OK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs the tool both ways and returns a description of the first difference.
pub fn diff_case(
    tool: &str,
    args: &[&str],
    inputs: &[(&str, &[u8])],
    stdin: &[u8],
) -> Result<(), String> {
    diff_case_bins(
        &oracle_bin(tool),
        &rust_bin(tool),
        tool,
        args,
        inputs,
        stdin,
    )
}

/// Like [`diff_case`] against the C tools built WITH libpng + zlib ([`oracle_png_dir`]).
pub fn diff_case_png(
    tool: &str,
    args: &[&str],
    inputs: &[(&str, &[u8])],
    stdin: &[u8],
) -> Result<(), String> {
    diff_case_bins(
        &oracle_png_dir().join(tool),
        &rust_bin(tool),
        tool,
        args,
        inputs,
        stdin,
    )
}

/// Like [`diff_case`] with an explicit C binary and the Rust tool of the same name.
pub fn diff_case_with(
    oracle: &Path,
    tool: &str,
    args: &[&str],
    inputs: &[(&str, &[u8])],
    stdin: &[u8],
) -> Result<(), String> {
    diff_case_bins(oracle, &rust_bin(tool), tool, args, inputs, stdin)
}

/// Like [`diff_case`] with explicit binaries for the C side and the Rust side.
pub fn diff_case_bins(
    oracle: &Path,
    rust: &Path,
    tool: &str,
    args: &[&str],
    inputs: &[(&str, &[u8])],
    stdin: &[u8],
) -> Result<(), String> {
    let o = run_bin(oracle, args, inputs, stdin);
    LAST_C_OK.with(|c| c.set(o.code == Some(0)));
    let r = run_bin(rust, args, inputs, stdin);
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
    /// Compare against the C tools built with libpng.
    pub png: bool,
    /// Matched cases in which the C tool itself exited with status 0 (the rest are matched failures).
    pub c_succeeded: usize,
}

impl Batch {
    pub fn new(name: &'static str) -> Self {
        Batch {
            name,
            matched: 0,
            failures: Vec::new(),
            png: false,
            c_succeeded: 0,
        }
    }
    /// A batch whose C side is the libpng-enabled build.
    pub fn new_png(name: &'static str) -> Self {
        Batch {
            png: true,
            ..Self::new(name)
        }
    }
    pub fn case(&mut self, tool: &str, args: &[&str], inputs: &[(&str, &[u8])], stdin: &[u8]) {
        let r = if self.png {
            diff_case_png(tool, args, inputs, stdin)
        } else {
            diff_case(tool, args, inputs, stdin)
        };
        match r {
            Ok(()) => {
                self.matched += 1;
                self.c_succeeded += LAST_C_OK.with(|c| c.get()) as usize;
            }
            Err(e) => self.failures.push(e),
        }
    }
    pub fn finish(self) {
        eprintln!(
            "{}: {} differential cases matched ({} of them with C exit status 0), {} differed",
            self.name,
            self.matched,
            self.c_succeeded,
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
