//! The MIPS oracle: the ORIGINAL libwebp C (`oracle/libwebp`) plus `crates/webp-difftest/mips/*.c`, cross-compiled
//! with Zig's clang for a freestanding mipsel target and run under qemu-user; and the end-to-end check of the
//! port's own MIPS dispatch on `mipsel-unknown-linux-musl`.
//!
//! The Zig and qemu binaries come from the pinned `cargo xtask fetch-mips-tools` step (into the git-ignored
//! `third_party/mips-tools`); a missing tool set is fetched through it on first use.

use crate::common::*;
use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One oracle variant: C define, zig target flags, emulated CPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: &'static str,
    pub define: &'static str,
    pub target: &'static [&'static str],
    pub cpu: &'static str,
}

/// Looks up `mips32`, `dsp` or `msa`.
pub fn variant(name: &str) -> Option<Variant> {
    match name {
        "mips32" => Some(Variant {
            name: "mips32",
            define: "MIPS_VARIANT_MIPS32",
            target: &["-target", "mipsel-freestanding", "-mcpu=mips32r2"],
            cpu: "24Kc",
        }),
        "dsp" => Some(Variant {
            name: "dsp",
            define: "MIPS_VARIANT_DSP",
            target: &["-target", "mipsel-freestanding", "-mcpu=mips32r2", "-mdspr2"],
            cpu: "74Kf",
        }),
        "msa" => Some(Variant {
            name: "msa",
            define: "MIPS_VARIANT_MSA",
            target: &["-target", "mipsel-freestanding-eabihf", "-mcpu=mips32r5", "-mmsa", "-mfp64"],
            cpu: "P5600",
        }),
        _ => None,
    }
}

/// True for the libwebp `dsp` sources that are for another architecture (and so are not built here).
pub fn skip_dsp_source(stem: &str) -> bool {
    ["sse2", "sse41", "avx2", "neon", "_vsx", "wasm"].iter().any(|k| stem.contains(k))
}

fn zig_path(root: &Path) -> PathBuf {
    root.join("third_party/mips-tools/zig/zig")
}

fn ensure_tools(root: &Path) -> Res<()> {
    if !is_executable(&zig_path(root)) {
        run_fetch_step(root, "fetch-mips-tools")?;
    }
    Ok(())
}

/// The compiler flags of the variant (also the build fingerprint: a change rebuilds every object).
fn cflags(v: &Variant, lib: &Path, src: &Path) -> Vec<String> {
    let mut f: Vec<String> = v.target.iter().map(|s| s.to_string()).collect();
    for s in [
        "-O2",
        "-fno-sanitize=undefined",
        "-ffreestanding",
        "-fno-builtin",
        "-fno-stack-protector",
        "-fno-pic",
        "-ffunction-sections",
        "-fdata-sections",
        "-w",
    ] {
        f.push(s.to_string());
    }
    f.push(format!("-D{}", v.define));
    f.push(format!("-I{}", src.join("include").display()));
    f.push(format!("-I{}", lib.display()));
    f.push(format!("-I{}", lib.join("src").display()));
    f.push(format!("-I{}", src.display()));
    f
}

fn sorted_c_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "c")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn needs_rebuild(s: &Path, o: &Path, newest_header: Option<std::time::SystemTime>) -> bool {
    let Ok(om) = fs::metadata(o).and_then(|m| m.modified()) else { return true };
    if fs::metadata(s).and_then(|m| m.modified()).map(|sm| sm > om).unwrap_or(true) {
        return true;
    }
    newest_header.is_some_and(|h| h > om)
}

/// Builds the oracle runner of `variant_name`; returns its path. Safe to call from concurrent processes (they
/// serialise on a lock file and build once).
pub fn build_oracle(root: &Path, variant_name: &str) -> Res<PathBuf> {
    let v = variant(variant_name).ok_or_else(|| format!("unknown variant {variant_name}"))?;
    ensure_tools(root)?;
    let zig = zig_path(root);
    let lib = root.join("oracle/libwebp");
    let src = root.join("crates/webp-difftest/mips");
    let out = root.join("third_party/mips-oracle").join(v.name);
    fs::create_dir_all(out.join("obj")).map_err(|e| format!("mkdir {}: {e}", out.display()))?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(out.join(".lock"))
        .map_err(|e| format!("open lock: {e}"))?;
    lock.lock().map_err(|e| format!("flock: {e}"))?; // held until `lock` is dropped at the end of the function

    let flags = cflags(&v, &lib, &src);
    // Objects are rebuilt when a source, a harness header or the compiler flags changed.
    let fingerprint = flags.join("\n");
    let fp_file = out.join("flags.txt");
    let flags_changed = fs::read_to_string(&fp_file).map(|s| s != fingerprint).unwrap_or(true);
    let newest_header = newest_mtime(&src, &|p| p.extension().is_some_and(|x| x == "h"));

    // (source, object) pairs: libwebp dsp (everything not for another architecture), two utils, the harness.
    let mut jobs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for f in sorted_c_files(&lib.join("src/dsp")) {
        let b = f.file_stem().unwrap().to_string_lossy().to_string();
        if skip_dsp_source(&b) {
            continue;
        }
        jobs.push((f, out.join("obj").join(format!("lib_{b}.o"))));
    }
    jobs.push((lib.join("src/utils/utils.c"), out.join("obj/lib_utils.o")));
    jobs.push((lib.join("src/utils/rescaler_utils.c"), out.join("obj/lib_rescaler_utils.o")));
    for f in sorted_c_files(&src) {
        let b = f.file_stem().unwrap().to_string_lossy().to_string();
        jobs.push((f, out.join("obj").join(format!("h_{b}.o"))));
    }
    let objs: Vec<PathBuf> = jobs.iter().map(|(_, o)| o.clone()).collect();
    let todo: Vec<&(PathBuf, PathBuf)> = jobs.iter().filter(|(s, o)| flags_changed || needs_rebuild(s, o, newest_header)).collect();

    // Compile up to 4 objects at a time.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failure: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    std::thread::scope(|sc| {
        for _ in 0..4.min(todo.len().max(1)) {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some((s, o)) = todo.get(i) else { break };
                if failure.lock().unwrap().is_some() {
                    break;
                }
                let tmp = PathBuf::from(format!("{}.tmp.o", o.display()));
                let st = Command::new(&zig).arg("cc").args(&flags).arg("-c").arg(s).arg("-o").arg(&tmp).stdout(Stdio::null()).status();
                let r = match st {
                    Ok(st) if st.success() => fs::rename(&tmp, o).map_err(|e| e.to_string()),
                    Ok(st) => Err(format!("zig cc failed on {}: {st}", s.display())),
                    Err(e) => Err(format!("cannot run zig: {e}")),
                };
                if let Err(e) = r {
                    *failure.lock().unwrap() = Some(e);
                }
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap() {
        return Err(e);
    }
    fs::write(&fp_file, &fingerprint).map_err(|e| e.to_string())?;

    let tmp_runner = out.join("runner.tmp");
    let mut link = Command::new(&zig);
    link.arg("cc").args(v.target);
    if v.name == "msa" {
        link.arg("-nostdlib");
    }
    link.args(["-static", "-Wl,--gc-sections", "-Wl,-e,__start"]).args(&objs).arg("-o").arg(&tmp_runner);
    link.stdout(Stdio::null());
    run_ok(&mut link)?;
    if v.name == "msa" {
        // Zig does not set EF_MIPS_NAN2008, which qemu's P5600 model insists on: set the flag in the ELF header
        // (byte 37).
        let mut f = fs::OpenOptions::new().write(true).open(&tmp_runner).map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(37)).and_then(|_| f.write_all(&[0x04])).map_err(|e| e.to_string())?;
    }
    let runner = out.join("runner");
    fs::rename(&tmp_runner, &runner).map_err(|e| e.to_string())?;
    drop(lock);
    Ok(runner)
}

/// The command that runs the runner of `variant_name` under qemu-user (stdin/stdout are the caller's to set up).
pub fn oracle_command(root: &Path, variant_name: &str) -> Res<Command> {
    let v = variant(variant_name).ok_or_else(|| "unknown variant".to_string())?;
    let mut c = Command::new(root.join("third_party/mips-tools/qemu/usr/bin/qemu-mipsel-static"));
    c.arg("-cpu").arg(v.cpu).arg(root.join("third_party/mips-oracle").join(v.name).join("runner"));
    Ok(c)
}

/// `build-mips-oracle <variant>`: prints the runner path.
pub fn cmd_build(args: &[String]) -> Res<i32> {
    let name = args.first().ok_or("usage: build-mips-oracle mips32|dsp|msa")?;
    let p = build_oracle(&repo_root(), name)?;
    println!("{}", p.display());
    Ok(0)
}

/// `run-mips-oracle <variant>`: cases on stdin, one result line per case on stdout; replaces this process by qemu.
pub fn cmd_run(args: &[String]) -> Res<i32> {
    use std::os::unix::process::CommandExt;
    let name = args.first().ok_or("usage: run-mips-oracle mips32|dsp|msa")?;
    let mut c = oracle_command(&repo_root(), name)?;
    let e = c.exec();
    Err(format!("cannot exec qemu: {e}"))
}

/// The zig command line of the mipsel linker wrapper for the given linker arguments.
pub fn zig_mipsel_linker_command(root: &Path, args: &[String]) -> Command {
    let mut c = Command::new(zig_path(root));
    c.args(["cc", "-target", "mipsel-linux-musleabi", "-mcpu=mips32r2"]).args(args);
    c
}

/// Linker wrapper for `cargo +nightly build -Zbuild-std --target mipsel-unknown-linux-musl` (see [`cmd_e2e`]).
pub fn cmd_zig_linker(args: &[String]) -> Res<i32> {
    use std::os::unix::process::CommandExt;
    let e = zig_mipsel_linker_command(&repo_root(), args).exec();
    Err(format!("cannot exec zig: {e}"))
}

/// Counts the lines of `a` that `diff a b` reports as removed or changed (`diff | grep -c '^<'`).
fn differing_lines(a: &Path, b: &Path) -> Res<usize> {
    let out = Command::new("diff").arg(a).arg(b).output().map_err(|e| format!("cannot run diff: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.starts_with('<')).count())
}

/// `mips-e2e [features]`: builds `webp-mips-check` for mipsel-unknown-linux-musl (nightly + build-std; the target
/// is tier 3 and has no prebuilt std), runs it under qemu-user with the MIPS backends enabled and with
/// `WEBP_RS_NO_SIMD=1` (scalar), and compares both with the output of the same program on the host.
/// `features`: comma list of mips-dsp-r2,mips-msa (default: both; pass "" for the MIPS32 backends only).
/// Needs `rustup toolchain install nightly -c rust-src` and network on the first run.
pub fn cmd_e2e(args: &[String]) -> Res<i32> {
    let root = repo_root();
    let features = args.first().cloned().unwrap_or_else(|| "mips-dsp-r2,mips-msa".to_string());
    let tgt = cargo_target_dir(&root);
    let tgt_mipsel = PathBuf::from(format!("{}-mipsel", tgt.display()));
    ensure_tools(&root)?;
    let cargo = || {
        let mut c = Command::new("cargo");
        c.env("PATH", path_with_cargo_bin()).current_dir(&root);
        c
    };
    run_ok_to_stderr(cargo().args(["build", "-p", "webp-mips-check", "--release"]))?;
    let host = tgt.join("release/webp-mips-check");

    // The linker wrapper is this very binary under another name (see main.rs).
    let bin_dir = root.join("third_party/mips-tools/bin");
    fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
    let link = bin_dir.join("zig-mipsel-linker");
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(std::env::current_exe().map_err(|e| e.to_string())?, &link).map_err(|e| format!("symlink: {e}"))?;
    run_ok_to_stderr(
        cargo()
            .env("CARGO_PROFILE_RELEASE_PANIC", "abort")
            .env("CARGO_TARGET_MIPSEL_UNKNOWN_LINUX_MUSL_LINKER", &link)
            .env("CARGO_TARGET_DIR", &tgt_mipsel)
            .args(["+nightly", "build", "-Zbuild-std=std,panic_abort", "--target", "mipsel-unknown-linux-musl", "--release"])
            .args(["-p", "webp-mips-check", "--features", &features]),
    )?;
    let bin = tgt_mipsel.join("mipsel-unknown-linux-musl/release/webp-mips-check");
    let qemu = root.join("third_party/mips-tools/qemu/usr/bin/qemu-mipsel-static");

    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("mips-e2e.{}.{nanos}", std::process::id()));
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let to_file = |name: &str| -> Res<Stdio> { Ok(Stdio::from(fs::File::create(tmp.join(name)).map_err(|e| e.to_string())?)) };
    // Like the shell script under `set -e`, a failing run aborts.
    run_ok(Command::new(&host).stdout(to_file("host.txt")?))?;
    run_ok(Command::new(&qemu).args(["-cpu", "74Kf"]).arg(&bin).stdout(to_file("mips-backends.txt")?))?;
    run_ok(Command::new(&qemu).args(["-cpu", "74Kf"]).arg(&bin).env("WEBP_RS_NO_SIMD", "1").stdout(to_file("mips-scalar.txt")?))?;
    let n = fs::read(tmp.join("host.txt")).map_err(|e| e.to_string())?.iter().filter(|&&b| b == b'\n').count();
    println!("host results: {n} lines");
    println!("mips scalar    vs host: {} differing lines", differing_lines(&tmp.join("host.txt"), &tmp.join("mips-scalar.txt"))?);
    println!(
        "mips backends  vs host: {} differing lines (features: {features})",
        differing_lines(&tmp.join("host.txt"), &tmp.join("mips-backends.txt"))?
    );
    println!("outputs kept in {}", tmp.display());
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_map_to_cpus_and_targets() {
        assert_eq!(variant("mips32").unwrap().cpu, "24Kc");
        assert_eq!(variant("dsp").unwrap().cpu, "74Kf");
        assert_eq!(variant("msa").unwrap().cpu, "P5600");
        assert!(variant("msa").unwrap().target.contains(&"-mmsa"));
        assert!(variant("dsp").unwrap().target.contains(&"-mdspr2"));
        assert!(variant("x86").is_none());
    }

    #[test]
    fn dsp_sources_for_other_architectures_are_skipped() {
        for s in ["enc_sse2", "dec_sse41", "lossless_avx2", "dec_neon", "enc_vsx", "yuv_wasm", "rescaler_neon"] {
            assert!(skip_dsp_source(s), "{s}");
        }
        for s in ["dec_mips32", "dec_msa", "lossless_enc_mips_dsp_r2", "cpu", "dec"] {
            assert!(!skip_dsp_source(s), "{s}");
        }
    }

    #[test]
    fn cflags_carry_target_define_and_includes() {
        let v = variant("dsp").unwrap();
        let f = cflags(&v, Path::new("/l"), Path::new("/s"));
        assert_eq!(&f[..4], ["-target", "mipsel-freestanding", "-mcpu=mips32r2", "-mdspr2"]);
        assert!(f.contains(&"-DMIPS_VARIANT_DSP".to_string()));
        assert!(f.contains(&"-I/s/include".to_string()));
        assert!(f.contains(&"-I/l/src".to_string()));
    }

    #[test]
    fn linker_wrapper_prepends_the_zig_target() {
        let c = zig_mipsel_linker_command(Path::new("/r"), &["-o".to_string(), "x".to_string()]);
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(args, ["cc", "-target", "mipsel-linux-musleabi", "-mcpu=mips32r2", "-o", "x"]);
        assert!(c.get_program().to_string_lossy().ends_with("third_party/mips-tools/zig/zig"));
    }

    #[test]
    fn rebuild_decision_follows_mtimes() {
        let d = std::env::temp_dir().join(format!("xtask-env-mips-test-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let (s, o) = (d.join("a.c"), d.join("a.o"));
        fs::write(&s, "x").unwrap();
        assert!(needs_rebuild(&s, &o, None), "missing object");
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&o, "x").unwrap();
        assert!(!needs_rebuild(&s, &o, None));
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        assert!(needs_rebuild(&s, &o, Some(later)), "newer header");
        fs::remove_dir_all(&d).unwrap();
    }
}
