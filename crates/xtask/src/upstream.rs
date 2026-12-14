//! `run-upstream-tests`: upstream libwebp's own test suite against the C library (control) and the Rust port.

use crate::deps;
use crate::fetch;
use crate::util::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str = "\
Runs upstream libwebp's own test suite (oracle/libwebp/tests) twice and prints a per-test table:

  control  the literal upstream CMake build (-DWEBP_BUILD_TESTS=ON) of the C library, then `ctest`;
  port     the same upstream test sources, unmodified, built against the Rust port's C ABI (libwebp_rs.a) by
           upstream-tests/CMakeLists.txt (same test names, environment and sharding), then `ctest`; the shell
           tests run with WEBP_BINDIR pointing at the Rust CLI tools (crates/webp-tools);
  rust     the Rust ports of the tests that need libwebp internals (crates/webp/tests/upstream_*.rs).

Usage: cargo xtask run-upstream-tests [--control-only | --port-only] [-j N] [--build-dir DIR] [--skip-deps]
                                      [--ctest-args \"ARGS\"]   (e.g. --ctest-args \"-R test_alpha\")

Environment:
  WEBP_TEST_DATA   an existing read-only clone of libwebp-test-data (copied, never written to). Default: the clone
                   in the main checkout's third_party/libwebp-test-data if there is one, else fetched at the pin.
  CARGO_TARGET_DIR where cargo builds (default: <repo>/target).

Everything third-party lands in the git-ignored third_party/; build trees go to --build-dir (default
<repo>/target/upstream-tests). Nothing outside the repository is written. Needs: cmake >= 3.20, a C/C++17 compiler,
git, curl, cargo. The first run builds abseil, googletest, libpng, libjpeg-turbo, libtiff and giflib (several
minutes) and the C library with all its tests.
";

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Both,
    Control,
    Port,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Opts {
    pub mode: Mode,
    pub jobs: String,
    pub skip_deps: bool,
    pub ctest_args: Vec<String>,
    pub build_dir: Option<PathBuf>,
}

#[derive(Debug)]
pub enum Parsed {
    Run(Opts),
    Help,
}

/// Parses the command line; an `Err` is a usage error (exit code 2).
pub fn parse_args(args: &[String]) -> std::result::Result<Parsed, String> {
    let mut o = Opts {
        mode: Mode::Both,
        jobs: "4".to_string(),
        skip_deps: false,
        ctest_args: Vec::new(),
        build_dir: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match a.as_str() {
            "--control-only" => o.mode = Mode::Control,
            "--port-only" => o.mode = Mode::Port,
            "-j" => o.jobs = value("-j")?,
            "--build-dir" => o.build_dir = Some(PathBuf::from(value("--build-dir")?)),
            "--skip-deps" => o.skip_deps = true,
            "--ctest-args" => {
                o.ctest_args = value("--ctest-args")?
                    .split_whitespace()
                    .map(str::to_string)
                    .collect()
            }
            "-h" | "--help" => return Ok(Parsed::Help),
            _ => return Err(format!("unknown argument: {a}")),
        }
    }
    Ok(Parsed::Run(o))
}

/// Exit code 2 for usage errors, 1 for failures, like the script.
pub fn entry(args: &[String]) -> std::result::Result<(), (i32, String)> {
    match parse_args(args) {
        Err(e) => Err((2, e)),
        Ok(Parsed::Help) => {
            print!("{USAGE}");
            Ok(())
        }
        Ok(Parsed::Run(o)) => execute(&o).map_err(|e| (1, e)),
    }
}

/// One `ctest` summary line: `  12/150 Test  #12: name ........   Passed    0.01 sec` -> `(name, status)`.
/// Mirrors `s/^ *[0-9]+\/[0-9]+ Test +#[0-9]+: ([^ ]+) \.+ *(\*\*\*)?([A-Za-z ]+[A-Za-z]).*$/\1 \3/`.
pub fn summarise_line(line: &str) -> Option<(String, String)> {
    let mut c = Cur::new(line, 0);
    while c.lit(" ") {}
    c.digits()?;
    if !c.lit("/") {
        return None;
    }
    c.digits()?;
    if !c.lit(" Test") {
        return None;
    }
    c.take_while(|ch| ch == ' ')?;
    if !c.lit("#") {
        return None;
    }
    c.digits()?;
    if !c.lit(": ") {
        return None;
    }
    let name = c.take_while(|ch| ch != ' ')?;
    if !c.lit(" ") {
        return None;
    }
    c.take_while(|ch| ch == '.')?;
    while c.lit(" ") {}
    c.lit("***");
    // `[A-Za-z ]+[A-Za-z]`: the longest run of letters and spaces, cut back to its last letter.
    let run = c.take_while(|ch| ch.is_ascii_alphabetic() || ch == ' ')?;
    let status = run.trim_end_matches(' ');
    if status.is_empty() {
        return None;
    }
    Some((name.to_string(), status.to_string()))
}

/// Per-test rows `name \t control \t port \t note`, sorted; mirrors the awk merge in the script.
pub fn merge_table(
    control: &[(String, String)],
    port: &[(String, String)],
    unsupported: &[(String, String)],
) -> Vec<[String; 4]> {
    let c: BTreeMap<&str, &str> = control
        .iter()
        .map(|(n, s)| (n.as_str(), s.as_str()))
        .collect();
    let r: BTreeMap<&str, &str> = port.iter().map(|(n, s)| (n.as_str(), s.as_str())).collect();
    let u: BTreeMap<&str, &str> = unsupported
        .iter()
        .map(|(n, s)| (n.as_str(), s.as_str()))
        .collect();
    let names: BTreeSet<&str> = c.keys().chain(r.keys()).chain(u.keys()).copied().collect();
    let mut rows: Vec<[String; 4]> = names
        .into_iter()
        .map(|n| {
            [
                n.to_string(),
                c.get(n).copied().unwrap_or("-").to_string(),
                r.get(n)
                    .copied()
                    .unwrap_or(if u.contains_key(n) {
                        "UNSUPPORTED"
                    } else {
                        "-"
                    })
                    .to_string(),
                u.get(n).copied().unwrap_or("").to_string(),
            ]
        })
        .collect();
    rows.sort();
    rows
}

/// `column -t -s <TAB>`: every cell but the last of a row is padded to the column width plus two spaces.
pub fn column_table(rows: &[Vec<String>]) -> String {
    let ncol = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..ncol)
        .map(|i| {
            rows.iter()
                .filter_map(|r| r.get(i))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();
    for r in rows {
        for (i, cell) in r.iter().enumerate() {
            out.push_str(cell);
            if i + 1 < r.len() {
                for _ in cell.chars().count()..widths[i] + 2 {
                    out.push(' ');
                }
            }
        }
        out.push('\n');
    }
    out
}

fn tail(path: &Path, n: usize) {
    if let Ok(s) = fs::read_to_string(path) {
        let lines: Vec<&str> = s.lines().collect();
        for l in &lines[lines.len().saturating_sub(n)..] {
            println!("{l}");
        }
    }
}

fn summarise_file(path: &Path) -> Vec<(String, String)> {
    fs::read_to_string(path)
        .map(|s| s.lines().filter_map(summarise_line).collect())
        .unwrap_or_default()
}

fn ctest(dir: &Path, jobs: &str, extra: &[String], log: &Path) -> Result<()> {
    let mut c = Command::new("ctest");
    c.current_dir(dir)
        .arg(format!("-j{jobs}"))
        .args(["--timeout", "900"])
        .args(extra);
    // Test failures are reported in the table, not as an error of this command.
    log_status(&mut c, log, false)?;
    Ok(())
}

fn execute(o: &Opts) -> Result<()> {
    let here = root();
    let jobs = o.jobs.as_str();
    let build = o
        .build_dir
        .clone()
        .unwrap_or_else(|| here.join("target/upstream-tests"));
    let up = here.join("oracle/libwebp");
    if !up.join("tests/CMakeLists.txt").is_file() {
        return Err("oracle/libwebp is missing: run `cargo xtask fetch-oracle`".to_string());
    }
    let tp = here.join("third_party");
    fs::create_dir_all(&build).ctx(format!("mkdir {}", build.display()))?;

    // Test data: reuse the shared read-only clone when there is one.
    let mut test_data = fetch::test_data_env();
    if test_data.is_none() {
        if let Ok(common) = capture(
            Command::new("git")
                .arg("-C")
                .arg(&here)
                .args(["rev-parse", "--git-common-dir"]),
        ) {
            let shared = here
                .join(common.trim())
                .join("../third_party/libwebp-test-data");
            if shared.is_dir() {
                test_data = shared.canonicalize().ok();
            }
        }
    }

    if !o.skip_deps {
        deps::build_upstream_test_deps(jobs, test_data.as_deref())?;
    }
    let deps_dir = tp.join("deps-install");
    let data = tp.join("upstream-test-data");

    if o.mode != Mode::Port {
        let ctl = build.join("control");
        let mut cfg = Command::new("cmake");
        cfg.arg("-S").arg(&up).arg("-B").arg(&ctl).args([
            "-DWEBP_BUILD_TESTS=ON",
            "-DWEBP_BUILD_VWEBP=OFF",
            "-DCMAKE_BUILD_TYPE=Release",
        ]);
        cfg.arg(format!("-DCMAKE_PREFIX_PATH={}", deps_dir.display()));
        cfg.arg(format!(
            "-DGIF_INCLUDE_DIR={}",
            deps_dir.join("include").display()
        ));
        cfg.arg(format!(
            "-DGIF_LIBRARY={}",
            deps_dir.join("lib/libgif.a").display()
        ));
        cfg.arg(format!(
            "-DFETCHCONTENT_SOURCE_DIR_LIBWEBP_TEST_DATA={}",
            data.display()
        ));
        cfg.arg(format!(
            "-DFETCHCONTENT_SOURCE_DIR_LIBYUV={}",
            tp.join("libyuv").display()
        ));
        cfg.arg("-DFETCHCONTENT_FULLY_DISCONNECTED=ON");
        run_logged(&mut cfg, &build.join("control-configure.log"), false)?;
        run_logged(
            Command::new("cmake")
                .arg("--build")
                .arg(&ctl)
                .arg(format!("-j{jobs}")),
            &build.join("control-build.log"),
            false,
        )?;
        ctest(&ctl, jobs, &o.ctest_args, &build.join("ctest-control.log"))?;
        tail(&build.join("ctest-control.log"), 4);
    }

    if o.mode != Mode::Control {
        let path = path_with_cargo();
        let tgt = match std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
            Some(t) => PathBuf::from(t),
            None => here.join("target"),
        };
        run(Command::new("cargo")
            .env("PATH", &path)
            .args([
                "build",
                "--release",
                &format!("-j{jobs}"),
                "-p",
                "webp-capi",
                "-p",
                "webp-tools",
            ])
            .current_dir(&here))?;
        let bindir = build.join("bindir-rs");
        let _ = fs::remove_dir_all(&bindir);
        fs::create_dir_all(bindir.join("tests")).ctx("mkdir bindir-rs/tests")?;
        for t in [
            "cwebp",
            "dwebp",
            "webpinfo",
            "webpmux",
            "img2webp",
            "webp_quality",
            "get_disto",
            "gif2webp",
            "anim_dump",
            "anim_diff",
        ] {
            symlink(&tgt.join("release").join(t), &bindir.join(t))?;
        }
        let mut cfg = Command::new("cmake");
        cfg.arg("-S")
            .arg(here.join("upstream-tests"))
            .arg("-B")
            .arg(build.join("port"));
        cfg.arg(format!("-DUP={}", up.display()));
        cfg.arg(format!(
            "-DRS_LIB={}",
            tgt.join("release/libwebp_rs.a").display()
        ));
        cfg.arg(format!("-DDEPS={}", deps_dir.display()));
        cfg.arg(format!("-DTEST_DATA={}", data.display()));
        cfg.arg(format!("-DLIBYUV_SRC={}", tp.join("libyuv").display()));
        cfg.arg(format!("-DWEBP_BINDIR={}", bindir.display()));
        run_logged(&mut cfg, &build.join("port-configure.log"), false)?;
        // `cmake --build ... -- -k`: keep going past build failures; unbuilt tests show up as failures in ctest.
        log_status(
            Command::new("cmake")
                .arg("--build")
                .arg(build.join("port"))
                .arg(format!("-j{jobs}"))
                .args(["--", "-k"]),
            &build.join("port-build.log"),
            false,
        )?;
        ctest(
            &build.join("port"),
            jobs,
            &o.ctest_args,
            &build.join("ctest-port.log"),
        )?;
        tail(&build.join("ctest-port.log"), 4);

        // Rust ports of the internal-symbol tests (one integration-test binary each).
        let rust_log = build.join("rust-ports.log");
        let mut t = Command::new("cargo");
        t.env("PATH", &path)
            .args(["test", "--release", &format!("-j{jobs}"), "-p", "webp"])
            .current_dir(&here);
        for test in [
            "upstream_bit_test",
            "upstream_dsp_test",
            "upstream_huffman",
            "upstream_dsp_misc",
            "upstream_mux_internals",
            "upstream_lossless_headers",
        ] {
            t.args(["--test", test]);
        }
        let status = log_status(&mut t, &rust_log, false)?;
        if status.success() {
            println!("rust ports: all passed");
        } else {
            println!("rust ports: FAILED (see {})", rust_log.display());
        }
        if let Ok(s) = fs::read_to_string(&rust_log) {
            for l in s.lines().filter(|l| l.starts_with("test result")) {
                println!("{l}");
            }
        }

        // Original C bit_test / dsp_test on the C library (control for the Rust ports); needs the control build.
        let ctl_tests = build.join("control/tests");
        if is_executable(&ctl_tests.join("dsp_test")) {
            for (name, label) in [
                ("bit_test", "C bit_test (control): "),
                ("dsp_test", "C dsp_test (control): "),
            ] {
                let out = Command::new(ctl_tests.join(name))
                    .stderr(Stdio::inherit())
                    .output()
                    .map_err(|e| format!("cannot run {name}: {e}"))?;
                for l in String::from_utf8_lossy(&out.stdout).lines() {
                    println!("{label}{l}");
                }
            }
        }
    }

    // Per-test table.
    let ctl_log = build.join("ctest-control.log");
    let port_log = build.join("ctest-port.log");
    let control = if ctl_log.is_file() {
        summarise_file(&ctl_log)
    } else {
        Vec::new()
    };
    let port = if port_log.is_file() {
        summarise_file(&port_log)
    } else {
        Vec::new()
    };
    let mut unsupported = Vec::new();
    if let Ok(s) = fs::read_to_string(build.join("port/port-test-status.tsv")) {
        for l in s.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.get(1) == Some(&"UNSUPPORTED") {
                unsupported.push((
                    f[0].to_string(),
                    f.get(2).copied().unwrap_or("").to_string(),
                ));
            }
        }
    }
    let table_path = build.join("upstream-tests-table.tsv");
    let mut tsv = String::from("test\tcontrol (C)\tport (Rust)\tnote\n");
    let rows = merge_table(&control, &port, &unsupported);
    for r in &rows {
        tsv.push_str(&r.join("\t"));
        tsv.push('\n');
    }
    fs::write(&table_path, &tsv).ctx(format!("write {}", table_path.display()))?;
    let mut all: Vec<Vec<String>> = vec![["test", "control (C)", "port (Rust)", "note"]
        .iter()
        .map(|s| s.to_string())
        .collect()];
    all.extend(rows.iter().map(|r| r.to_vec()));
    println!();
    print!("{}", column_table(&all[..all.len().min(400)]));
    println!();
    println!("table: {}", table_path.display());
    for (log, label) in [(&ctl_log, "control: "), (&port_log, "port:    ")] {
        if let Ok(s) = fs::read_to_string(log) {
            for l in s.lines().filter(|l| l.contains("tests passed")) {
                println!("{label}{l}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn opts(a: &[&str]) -> Opts {
        match parse_args(&v(a)).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => panic!("unexpected help"),
        }
    }

    #[test]
    fn defaults() {
        let o = opts(&[]);
        assert_eq!(
            o,
            Opts {
                mode: Mode::Both,
                jobs: "4".into(),
                skip_deps: false,
                ctest_args: vec![],
                build_dir: None
            }
        );
    }

    #[test]
    fn documented_flags() {
        let o = opts(&[
            "--port-only",
            "-j",
            "8",
            "--skip-deps",
            "--build-dir",
            "/tmp/b",
            "--ctest-args",
            "-R test_alpha",
        ]);
        assert_eq!(o.mode, Mode::Port);
        assert_eq!(o.jobs, "8");
        assert!(o.skip_deps);
        assert_eq!(o.build_dir, Some(PathBuf::from("/tmp/b")));
        assert_eq!(o.ctest_args, v(&["-R", "test_alpha"]));
        assert_eq!(opts(&["--control-only"]).mode, Mode::Control);
    }

    #[test]
    fn bad_arguments_are_usage_errors() {
        assert!(parse_args(&v(&["--bogus"]))
            .unwrap_err()
            .contains("unknown argument"));
        assert!(parse_args(&v(&["-j"])).is_err());
        assert!(matches!(parse_args(&v(&["--help"])), Ok(Parsed::Help)));
        assert!(matches!(parse_args(&v(&["-h"])), Ok(Parsed::Help)));
        assert_eq!(entry(&v(&["--bogus"])).unwrap_err().0, 2);
    }

    #[test]
    fn ctest_lines() {
        let l = "  1/150 Test   #1: test_alpha ........   Passed    0.01 sec";
        assert_eq!(
            summarise_line(l),
            Some(("test_alpha".into(), "Passed".into()))
        );
        let l = "  7/150 Test   #7: bit_test .....***Failed    0.50 sec";
        assert_eq!(
            summarise_line(l),
            Some(("bit_test".into(), "Failed".into()))
        );
        let l = " 10/150 Test  #10: x ..***Not Run   0.00 sec";
        assert_eq!(summarise_line(l), Some(("x".into(), "Not Run".into())));
        let l = " 11/150 Test  #11: y ..***Timeout  900.00 sec";
        assert_eq!(summarise_line(l), Some(("y".into(), "Timeout".into())));
        assert_eq!(
            summarise_line("100% tests passed, 0 tests failed out of 150"),
            None
        );
        assert_eq!(summarise_line("Test project /x"), None);
    }

    #[test]
    fn table_merge_and_column() {
        let c = vec![
            ("a".to_string(), "Passed".to_string()),
            ("b".to_string(), "Passed".to_string()),
        ];
        let r = vec![("a".to_string(), "Failed".to_string())];
        let u = vec![
            ("b".to_string(), "needs X".to_string()),
            ("z".to_string(), "no".to_string()),
        ];
        let rows = merge_table(&c, &r, &u);
        assert_eq!(rows[0], ["a", "Passed", "Failed", ""]);
        assert_eq!(rows[1], ["b", "Passed", "UNSUPPORTED", "needs X"]);
        assert_eq!(rows[2], ["z", "-", "UNSUPPORTED", "no"]);
        let t = column_table(&[
            v(&["test", "control (C)", "x", ""]),
            v(&["a", "P", "Q", "note"]),
        ]);
        assert_eq!(t, "test  control (C)  x  \na     P            Q  note\n");
    }
}
