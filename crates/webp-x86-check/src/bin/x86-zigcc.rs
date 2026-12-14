//! C compiler wrapper for the x86-64 oracle build: `cc`-crate build scripts call it as `$CC <args>`; it runs
//! `zig cc -target <zig target> -ffp-contract=off <args>` and drops the `--target=<rust triple>` argument the `cc` crate
//! adds (Zig does not parse Rust target triples). Configuration comes from the environment, set by `webp-x86-check`:
//! `WEBP_X86_ZIG` (path of the zig binary), `WEBP_X86_ZIG_TARGET` (default `x86_64-linux-musl`),
//! `WEBP_X86_CFLAGS` (extra flags, whitespace separated), `WEBP_X86_GATHER_EMU` (a header pre-included only when
//! `sharpyuv_avx2.c` is compiled: it replaces the `vpgatherdd` intrinsic by plain loads) and
//! `ZIG_GLOBAL_CACHE_DIR` / `ZIG_LOCAL_CACHE_DIR`.
use std::process::{exit, Command};

fn main() {
    let zig =
        std::env::var("WEBP_X86_ZIG").expect("WEBP_X86_ZIG (path of the zig binary) is not set");
    let target =
        std::env::var("WEBP_X86_ZIG_TARGET").unwrap_or_else(|_| "x86_64-linux-musl".into());
    let extra = std::env::var("WEBP_X86_CFLAGS").unwrap_or_default();
    let mut cmd = Command::new(zig);
    cmd.arg("cc")
        .arg("-target")
        .arg(target)
        .arg("-ffp-contract=off");
    for a in std::env::args().skip(1) {
        if a.starts_with("--target=") || a == "-fuse-ld=lld" {
            continue;
        }
        if a.ends_with("/sharpyuv_avx2.c") {
            if let Ok(h) = std::env::var("WEBP_X86_GATHER_EMU") {
                cmd.arg("-include").arg(h);
            }
        }
        cmd.arg(a);
    }
    // After the arguments of the build script, so that e.g. an `-O1` here wins over the `cc` crate's `-O2`.
    cmd.args(extra.split_whitespace());
    match cmd.status() {
        Ok(s) => exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("x86-zigcc: cannot run zig: {e}");
            exit(1);
        }
    }
}
