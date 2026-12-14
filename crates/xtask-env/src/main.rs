//! `cargo xtask-env <command>`: the test-environment commands of the repository.
//!
//! Also a multi-call binary: invoked through a symlink named `zig-mipsel-linker` or `zigcc-aarch64-windows` it acts
//! as that linker wrapper (cargo needs a plain executable path as the linker).

use std::process::ExitCode;
use xtask_env::{common::Res, mips, viewer_oracle, wic};

const USAGE: &str = "usage: cargo xtask-env <command> [args]

commands:
  build-mips-oracle <mips32|dsp|msa>   build the MIPS oracle runner (original libwebp C, Zig cross-compiled)
  run-mips-oracle <mips32|dsp|msa>     run it under qemu-user: cases on stdin, one result line per case on stdout
  mips-e2e [features]                  end-to-end MIPS check on mipsel-unknown-linux-musl under qemu
                                       (features: comma list of mips-dsp-r2,mips-msa; default both; \"\" = MIPS32 only)
  zig-mipsel-linker <linker args>      linker wrapper used by mips-e2e (also reachable as a symlink name)
  build-viewer-oracle                  build the C oracles of the viewer window tests (third_party/viewer-oracle)
  test-viewer-gui [scenario...]        the viewer window layer under Xvfb against the original C
  wic-wine                             WIC under Wine vs the original C wicdec.c (needs ZIG and WINE_ROOT)
  wic-make-inputs <out-dir>            write the small image files of the wic-wine run
  zigcc-aarch64-windows <args>         linker wrapper for aarch64-pc-windows-gnullvm via zig cc (needs ZIG)

The fetch steps these commands need are `cargo xtask fetch-mips-tools`, `fetch-oracle`, `fetch-freeglut`,
`fetch-sdl`, `fetch-glut-sw` and `gen-font-9x15`.";

fn dispatch(cmd: &str, args: &[String]) -> Res<i32> {
    match cmd {
        "build-mips-oracle" => mips::cmd_build(args),
        "run-mips-oracle" => mips::cmd_run(args),
        "mips-e2e" => mips::cmd_e2e(args),
        "zig-mipsel-linker" => mips::cmd_zig_linker(args),
        "build-viewer-oracle" => viewer_oracle::cmd_build(args),
        "test-viewer-gui" => xtask_env::test_viewer_gui(args),
        "wic-wine" => wic::cmd_wic_wine(args),
        "wic-make-inputs" => wic::cmd_make_inputs(args),
        "zigcc-aarch64-windows" => wic::cmd_zigcc_linker(args),
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(0)
        }
        _ => {
            eprintln!("unknown command {cmd:?}\n\n{USAGE}");
            Ok(2)
        }
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().collect();
    let prog = std::path::Path::new(&argv[0]).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let (cmd, rest): (String, Vec<String>) = match prog.as_str() {
        "zig-mipsel-linker" | "zigcc-aarch64-windows" => (prog, argv[1..].to_vec()),
        _ => match argv.get(1) {
            Some(c) => (c.clone(), argv[2..].to_vec()),
            None => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        },
    };
    match dispatch(&cmd, &rest) {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("{cmd}: {e}");
            ExitCode::from(1)
        }
    }
}
