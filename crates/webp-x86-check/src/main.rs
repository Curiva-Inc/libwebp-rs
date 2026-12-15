//! Runs the differential test programs of `webp-difftest` for the x86-64 SIMD backends (SSE2, SSE4.1, AVX2) of the
//! port against the original C libwebp built with the same instruction sets, both as x86-64 code under `qemu-user`.
//!
//! ```text
//! cargo run --release -p webp-x86-check -- [options]
//!   --cpu <list>     qemu CPU models, comma separated (default: max,Haswell,Nehalem,qemu64)
//!   --suite <name>   dsp (default): dsp_*, simd_neon_*, sharpyuv_*, x86_*   all: also dec_*, enc_*, demux_*, mux_*,
//!                    utils_*, threads_*
//!   --only <prefix>  run only the test programs whose name starts with <prefix> (repeatable; overrides --suite)
//!   --fma            build the port with `-C target-feature=+fma` and the C with `-mfma -ffp-contract=fast`
//!                    (separate target directory); only meaningful for CPU models with FMA (max, Haswell)
//!   --hw-gather      build the port with the AVX2 hardware gather in sharpyuv (feature `webp/hw-gather`); the C
//!                    gather stays emulated (see c/x86_gather_emu.h), so this tests the port's gather instruction
//!   --timeout <s>    per test program (default 1500)
//!   --no-fetch       do not run `cargo xtask fetch-mips-tools` when the Zig / qemu tools are missing
//! ```
//!
//! What it does: makes sure the pinned Zig and qemu-user (`third_party/mips-tools`, fetched by the existing
//! `cargo xtask fetch-mips-tools`) are present, writes a few helper files under `<target>/x86-check`, builds the
//! difftest programs for `x86_64-unknown-linux-musl` (the original C through `zig cc`, see `src/bin/x86-zigcc.rs`),
//! runs each one under `qemu-x86_64-static -cpu <model>` and prints, per CPU model, the number of differential cases
//! the passing test programs reported. Test programs that fail are listed; the process exits non-zero.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};
use std::time::{Duration, Instant};

const RUST_TARGET: &str = "x86_64-unknown-linux-musl";

struct Opts {
    cpus: Vec<String>,
    suite_all: bool,
    only: Vec<String>,
    fma: bool,
    hw_gather: bool,
    timeout: Duration,
    fetch: bool,
}

fn parse_args() -> Opts {
    let mut o = Opts {
        cpus: ["max", "Haswell", "Nehalem", "qemu64"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        suite_all: false,
        only: Vec::new(),
        fma: false,
        hw_gather: false,
        timeout: Duration::from_secs(1500),
        fetch: true,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cpu" => {
                o.cpus = args
                    .next()
                    .expect("--cpu needs a value")
                    .split(',')
                    .map(String::from)
                    .collect()
            }
            "--suite" => match args.next().expect("--suite needs a value").as_str() {
                "dsp" => o.suite_all = false,
                "all" => o.suite_all = true,
                s => die(&format!("unknown suite `{s}` (dsp or all)")),
            },
            "--only" => o.only.push(args.next().expect("--only needs a value")),
            "--fma" => o.fma = true,
            "--hw-gather" => o.hw_gather = true,
            "--timeout" => {
                let s: u64 = args
                    .next()
                    .expect("--timeout needs a value")
                    .parse()
                    .expect("--timeout: seconds");
                o.timeout = Duration::from_secs(s);
            }
            "--no-fetch" => o.fetch = false,
            "-h" | "--help" => {
                println!("see the documentation at the top of crates/webp-x86-check/src/main.rs");
                exit(0);
            }
            other => die(&format!("unknown option `{other}`")),
        }
    }
    o
}

fn die(msg: &str) -> ! {
    eprintln!("webp-x86-check: {msg}");
    exit(2);
}

fn selected(name: &str, o: &Opts) -> bool {
    if !o.only.is_empty() {
        return o.only.iter().any(|p| name.starts_with(p.as_str()));
    }
    let dsp = ["dsp_", "simd_neon_", "sharpyuv_", "x86_"];
    let all = ["dec_", "enc_", "demux_", "mux_", "utils_", "threads_"];
    dsp.iter().any(|p| name.starts_with(p))
        || (o.suite_all && all.iter().any(|p| name.starts_with(p)))
}

/// The number before "differential cases matched" on every such line of `log`, summed.
fn count_cases(log: &str) -> u64 {
    let mut total = 0u64;
    for line in log.lines() {
        let Some(pos) = line.find("differential cases matched") else {
            continue;
        };
        // Nearest all-digit token before the phrase ("N differential ...", "N NEON-vs-scalar differential ...").
        let n = line[..pos]
            .split(|c: char| !c.is_ascii_digit() && c != '_')
            .rev()
            .find(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '_'))
            .and_then(|t| t.replace('_', "").parse::<u64>().ok());
        total += n.unwrap_or(0);
    }
    total
}

/// `(passed, failed)` summed over every `test result:` line.
fn count_tests(log: &str) -> (u64, u64) {
    let (mut p, mut f) = (0, 0);
    for line in log.lines().filter(|l| l.starts_with("test result:")) {
        let num = |key: &str| -> u64 {
            line.split(';')
                .find(|s| s.contains(key))
                .and_then(|s| {
                    s.split_whitespace()
                        .rev()
                        .nth(1)
                        .or(s.split_whitespace().next())
                })
                .and_then(|t| t.parse().ok())
                .unwrap_or(0)
        };
        p += num("passed");
        f += num("failed");
    }
    (p, f)
}

fn run_with_timeout(mut cmd: Command, log: &Path, timeout: Duration) -> Option<i32> {
    let out = fs::File::create(log).expect("create log");
    let err = out.try_clone().expect("clone log handle");
    let mut child = cmd
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err))
        .spawn()
        .expect("spawn qemu");
    let start = Instant::now();
    loop {
        if let Some(st) = child.try_wait().expect("wait") {
            return Some(st.code().unwrap_or(-1));
        }
        if start.elapsed() > timeout {
            let _ = child.kill(); // the child this program started, nothing else
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn main() {
    let o = parse_args();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root");
    let tools = root.join("third_party/mips-tools");
    let zig = tools.join("zig/zig");
    let qemu = tools.join("qemu/usr/bin/qemu-x86_64-static");
    if (!zig.exists() || !qemu.exists()) && o.fetch {
        eprintln!("fetching the pinned Zig and qemu-user (cargo xtask fetch-mips-tools) ...");
        let st = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .args(["run", "--release", "-p", "xtask", "--", "fetch-mips-tools"])
            .current_dir(&root)
            .status();
        if !matches!(st, Ok(s) if s.success()) {
            die("cargo xtask fetch-mips-tools failed");
        }
    }
    if !zig.exists() || !qemu.exists() {
        die(&format!(
            "{} or {} is missing (run `cargo xtask fetch-mips-tools`)",
            zig.display(),
            qemu.display()
        ));
    }
    let zigcc = std::env::current_exe()
        .expect("current exe")
        .with_file_name("x86-zigcc");
    if !zigcc.exists() {
        // `cargo run` builds only the binary it runs, so build the wrapper next to it when it is missing.
        let profile_dir = zigcc.parent().expect("exe dir");
        let target_dir = profile_dir.parent().expect("target dir");
        let built = Command::new("cargo")
            .args(["build", "--release", "-p", "webp-x86-check", "--bin", "x86-zigcc", "--target-dir"])
            .arg(target_dir)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !built || !zigcc.exists() {
            die("x86-zigcc not found next to this program and building it failed; run `cargo build --release -p webp-x86-check --bins`");
        }
    }

    // Helper files: a zconf.h for zlib.h (the vendored zlib ships it as zconf.h.included) and an empty libpthread.a
    // (the oracle crate asks for `-lpthread`, which Rust's self-contained musl does not ship).
    let target_base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let work = target_base.join(if o.fma { "x86-check-fma" } else { "x86-check" });
    let (inc, lib, logs) = (work.join("inc"), work.join("lib"), work.join("logs"));
    for d in [
        &inc,
        &lib,
        &logs,
        &work.join("zig-cache"),
        &work.join("target"),
    ] {
        fs::create_dir_all(d).expect("create work dir");
    }
    fs::copy(
        root.join("third_party/zlib/zconf.h.included"),
        inc.join("zconf.h"),
    )
    .expect(
        "third_party/zlib/zconf.h.included (the vendored zlib is needed by the difftest crate)",
    );
    fs::write(lib.join("libpthread.a"), b"!<arch>\n").expect("write libpthread.a");

    let mut cflags = format!("-I{} -Wno-implicit-function-declaration", inc.display());
    let mut rustflags = format!(
        "-Clinker=rust-lld -Clinker-flavor=ld.lld -Lnative={}",
        lib.display()
    );
    if o.fma {
        cflags.push_str(" -mfma -ffp-contract=fast");
        rustflags.push_str(" -Ctarget-feature=+fma");
    }
    let features = if o.hw_gather {
        "simd,webp/hw-gather"
    } else {
        "simd"
    };

    let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    build
        .current_dir(&root)
        .args([
            "test",
            "-p",
            "webp-difftest",
            "--features",
            features,
            "--release",
            "--target",
            RUST_TARGET,
            "-j",
            "4",
            "--no-run",
        ])
        .env("CARGO_TARGET_DIR", work.join("target"))
        .env("CC_x86_64_unknown_linux_musl", &zigcc)
        .env(
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS",
            &rustflags,
        )
        .env("WEBP_X86_ZIG", &zig)
        .env("WEBP_X86_CFLAGS", &cflags)
        .env(
            "WEBP_X86_GATHER_EMU",
            root.join("crates/webp-x86-check/c/x86_gather_emu.h"),
        )
        .env("ZIG_GLOBAL_CACHE_DIR", work.join("zig-cache"))
        .env("ZIG_LOCAL_CACHE_DIR", work.join("zig-cache"))
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
    eprintln!("building the difftest programs for {RUST_TARGET} (features: {features}) ...");
    let out = build.output().expect("run cargo");
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        eprintln!("{stderr}");
        die("cargo build failed");
    }
    // "  Executable tests/dsp_pixel_alpha.rs (path)"
    let mut bins: Vec<(String, PathBuf)> = Vec::new();
    for line in stderr.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("Executable tests/") {
            if let (Some(name), Some(open)) = (rest.split(".rs").next(), rest.rfind('(')) {
                let path = rest[open + 1..].trim_end_matches(')');
                let path = if Path::new(path).is_absolute() {
                    PathBuf::from(path)
                } else {
                    root.join(path)
                };
                bins.push((name.to_string(), path));
            }
        }
    }
    bins.retain(|(n, _)| selected(n, &o));
    bins.sort();
    if bins.is_empty() {
        die("no test program selected");
    }

    let mut failed_any = false;
    for cpu in &o.cpus {
        println!(
            "=== qemu-x86_64 -cpu {cpu}{}{} ===",
            if o.fma { "  [fma build]" } else { "" },
            if o.hw_gather { "  [hw gather]" } else { "" }
        );
        let (mut cases, mut passed, mut failed) = (0u64, 0u64, 0u64);
        let mut bad: Vec<String> = Vec::new();
        for (name, bin) in &bins {
            let log = logs.join(format!("{}-{name}.log", cpu.replace('/', "_")));
            let mut cmd = Command::new(&qemu);
            cmd.args(["-cpu", cpu])
                .arg(bin)
                .args(["--test-threads=4", "--nocapture"]);
            let t = Instant::now();
            let rc = run_with_timeout(cmd, &log, o.timeout);
            let mut text = String::new();
            let _ = fs::File::open(&log).and_then(|mut f| f.read_to_string(&mut text));
            let (p, f) = count_tests(&text);
            let c = count_cases(&text);
            let status = match rc {
                Some(0) if f == 0 => "ok",
                Some(_) => "FAILED",
                None => "TIMEOUT",
            };
            println!(
                "  {name:<28} {status:<8} {p:>3} passed {f:>2} failed {c:>12} cases {:>5}s",
                t.elapsed().as_secs()
            );
            if status == "ok" {
                cases += c;
            } else {
                failed_any = true;
                bad.push(format!("{name} ({status}, log {})", log.display()));
            }
            passed += p;
            failed += f;
        }
        // Tests that stop at their first mismatch cannot say how many cases would differ: a failed test counts as one.
        println!(
            "  -> {cases} differential cases matched ({failed} mismatches: failed tests, each stops at its first); {passed} tests passed"
        );
        for b in bad {
            println!("  !! {b}");
        }
    }
    println!("logs: {}", logs.display());
    exit(if failed_any { 1 } else { 0 });
}
