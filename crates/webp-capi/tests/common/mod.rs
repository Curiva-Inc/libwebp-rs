// Test harness: builds the ORIGINAL C libwebp (oracle/libwebp) and this crate's libwebp_rs staticlib, compiles the
// C test programs against each with the system `cc`, and compares what they print. BSD-3-Clause (libwebp).
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub struct Libs {
    pub root: PathBuf,
    pub oracle_src: PathBuf,
    pub c_lib: PathBuf,
    pub rs_lib: PathBuf,
    pub work: PathBuf,
}

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn run_ok(cmd: &mut Command, what: &str) {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("{what}: cannot spawn: {e}"));
    if !out.status.success() {
        panic!(
            "{what} failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn c_sources(oracle: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for d in [
        "src/dec",
        "src/dsp",
        "src/enc",
        "src/utils",
        "src/demux",
        "src/mux",
        "sharpyuv",
    ] {
        let mut v: Vec<_> = std::fs::read_dir(oracle.join(d))
            .unwrap_or_else(|_| panic!("oracle missing: run `cargo xtask fetch-oracle` ({d})"))
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "c"))
            .filter(|p| {
                let n = p.file_name().unwrap().to_string_lossy().to_string();
                !(n.contains("_mips")
                    || n.contains("_msa")
                    || n.contains("avx2")
                    || n.contains("sse41")
                    || n.contains("sse2")
                    || n.contains("neon"))
            })
            .collect();
        v.sort();
        files.extend(v);
    }
    files
}

/// Compiles the pinned original C library (scalar paths only, like the webp-oracle crate) into a static archive.
fn build_c_lib(oracle: &Path, dir: &Path) -> PathBuf {
    let lib = dir.join("libwebp_c.a");
    if lib.exists() {
        return lib;
    }
    std::fs::create_dir_all(dir.join("obj")).unwrap();
    let cfg = dir.join("include/src/webp");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.h"), "").unwrap(); // empty config.h + HAVE_CONFIG_H disables SIMD autodetection
    let files = c_sources(oracle);
    let objs: Vec<PathBuf> = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            dir.join("obj").join(format!(
                "{i}_{}.o",
                f.file_stem().unwrap().to_string_lossy()
            ))
        })
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= files.len() {
                    break;
                }
                run_ok(
                    Command::new("cc")
                        .args([
                            "-c",
                            "-O2",
                            "-w",
                            "-DHAVE_CONFIG_H",
                            "-DWEBP_USE_THREAD",
                            "-I",
                        ])
                        .arg(oracle)
                        .arg("-I")
                        .arg(oracle.join("src"))
                        .arg("-I")
                        .arg(dir.join("include"))
                        .arg(&files[i])
                        .arg("-o")
                        .arg(&objs[i]),
                    &format!("cc {}", files[i].display()),
                );
            });
        }
    });
    let tmp = dir.join("libwebp_c.a.tmp");
    let _ = std::fs::remove_file(&tmp);
    run_ok(Command::new("ar").arg("rcs").arg(&tmp).args(&objs), "ar");
    std::fs::rename(&tmp, &lib).unwrap();
    lib
}

/// Builds `libwebp_rs.a` (release) with a nested cargo, in the same target directory.
fn build_rs_lib(target_dir: &Path) -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    run_ok(
        Command::new(cargo)
            .args([
                "build",
                "-p",
                "webp-capi",
                "--release",
                "--lib",
                "--target-dir",
            ])
            .arg(target_dir)
            .current_dir(manifest()),
        "cargo build -p webp-capi --release",
    );
    let lib = target_dir.join("release/libwebp_rs.a");
    assert!(lib.exists(), "staticlib not built: {}", lib.display());
    lib
}

pub fn libs() -> &'static Libs {
    static L: OnceLock<Libs> = OnceLock::new();
    L.get_or_init(|| {
        let root = manifest().join("../..");
        let oracle_src = root.join("oracle/libwebp");
        assert!(
            oracle_src.join("src/webp/decode.h").exists(),
            "oracle missing: run `cargo xtask fetch-oracle`"
        );
        let tmpdir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        let target_dir = tmpdir.parent().unwrap().to_path_buf();
        let work = tmpdir.join("capi-c");
        std::fs::create_dir_all(&work).unwrap();
        let c_lib = build_c_lib(&oracle_src, &work.join("oracle"));
        let rs_lib = build_rs_lib(&target_dir);
        Libs {
            root,
            oracle_src,
            c_lib,
            rs_lib,
            work,
        }
    })
}

#[derive(Clone, Copy, Debug)]
pub enum Which {
    Oracle,
    Rust,
}

/// Compiles `tests/c/<prog>.c` against the chosen library; returns the executable (cached per library build).
pub fn compile(prog: &str, which: Which) -> PathBuf {
    let l = libs();
    let tag = match which {
        Which::Oracle => "c",
        Which::Rust => "rs",
    };
    let exe = l.work.join(format!("{prog}.{tag}"));
    let src = manifest().join(format!("tests/c/{prog}.c"));
    let lib = match which {
        Which::Oracle => &l.c_lib,
        Which::Rust => &l.rs_lib,
    };
    let newest = [&src, lib]
        .iter()
        .filter_map(|p| p.metadata().ok()?.modified().ok())
        .max();
    let fresh = exe
        .metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .zip(newest)
        .is_some_and(|(e, n)| e >= n);
    if !fresh {
        let mut cmd = Command::new("cc");
        cmd.args(["-O1", "-w", "-I"])
            .arg(l.oracle_src.join("src"))
            .arg("-I")
            .arg(manifest().join("tests/c"))
            .arg(&src)
            .arg(lib)
            .args(["-lpthread", "-ldl", "-lm", "-o"])
            .arg(&exe);
        run_ok(&mut cmd, &format!("cc {prog} ({tag})"));
    }
    exe
}

pub struct RunOut {
    pub code: Option<i32>,
    pub stdout: String,
}

pub fn run(exe: &Path, args: &[String]) -> RunOut {
    let out = Command::new(exe)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("run {}: {e}", exe.display()));
    RunOut {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
    }
}

/// Runs the program from both libraries with `args`; panics with the first differing line on mismatch.
/// Returns the number of lines compared.
pub fn compare(prog: &str, label: &str, args: &[String]) -> usize {
    let (c, r) = prebuilt(prog);
    let a = run(&c, args);
    let b = run(&r, args);
    if a.code != b.code || a.stdout != b.stdout {
        let (la, lb): (Vec<_>, Vec<_>) = (a.stdout.lines().collect(), b.stdout.lines().collect());
        let mut msg = format!(
            "{prog} [{label}]: exit C={:?} Rust={:?}; lines C={} Rust={}\n",
            a.code,
            b.code,
            la.len(),
            lb.len()
        );
        for i in 0..la.len().max(lb.len()) {
            if la.get(i) != lb.get(i) {
                msg += &format!(
                    "first diff at line {}:\n  C   : {:?}\n  Rust: {:?}\n",
                    i + 1,
                    la.get(i),
                    lb.get(i)
                );
                break;
            }
        }
        panic!("{msg}");
    }
    assert!(
        a.code == Some(0),
        "{prog} [{label}] exited with {:?}",
        a.code
    );
    assert!(!a.stdout.is_empty(), "{prog} [{label}] printed nothing");
    a.stdout.lines().count()
}

/// Both executables of `prog`, compiled exactly once per test process.
pub fn prebuilt(prog: &str) -> (PathBuf, PathBuf) {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static CACHE: OnceLock<Mutex<HashMap<String, (PathBuf, PathBuf)>>> = OnceLock::new();
    let mut m = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    m.entry(prog.to_string())
        .or_insert_with(|| (compile(prog, Which::Oracle), compile(prog, Which::Rust)))
        .clone()
}

pub fn write_file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = libs().work.join("inputs");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

pub fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Runs `f(i)` for every index on a small worker pool; collects the results.
pub fn par_map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: std::sync::Mutex<Vec<(usize, T)>> = std::sync::Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= n {
                    break;
                }
                let v = f(i);
                out.lock().unwrap().push((i, v));
            });
        }
    });
    let mut v = out.into_inner().unwrap();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}
