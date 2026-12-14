//! `cargo xtask <command>`: the repository's developer and test tooling (fetching pinned oracle sources, running the
//! upstream test suite, regenerating tables, checking bindings). Test and development tooling only; nothing here is
//! part of the port.

mod deps;
mod fetch;
mod gen_font;
mod gen_tiff;
mod sha256;
mod upstream;
mod util;
mod wic;

use std::process::ExitCode;
use util::Result;

type Cmd = fn(&[String]) -> Result<()>;

const COMMANDS: &[(&str, Cmd, &str)] = &[
    (
        "fetch-oracle",
        fetch::oracle,
        "original C libwebp at the pinned commit -> oracle/libwebp",
    ),
    (
        "fetch-libjpeg",
        fetch::libjpeg,
        "libjpeg-turbo 3.2.1 -> third_party/libjpeg-turbo",
    ),
    (
        "fetch-libtiff",
        fetch::libtiff,
        "libtiff v4.7.2 -> third_party/libtiff",
    ),
    (
        "fetch-zlib-png",
        fetch::zlib_png,
        "zlib v1.3.1 and libpng v1.6.59 -> third_party/",
    ),
    (
        "fetch-test-data",
        fetch::test_data,
        "libwebp-test-data (pinned) -> third_party/libwebp-test-data",
    ),
    (
        "fetch-upstream-test-deps",
        fetch::upstream_test_deps,
        "googletest, abseil, libyuv, upstream test data -> third_party/",
    ),
    (
        "fetch-freeglut",
        fetch::freeglut,
        "freeglut v3.8.0 -> third_party/freeglut",
    ),
    (
        "fetch-glut-sw",
        fetch::glut_sw,
        "build static freeglut (X11/GLX) -> third_party/glut-sw",
    ),
    (
        "fetch-sdl",
        fetch::sdl,
        "SDL2 release-2.32.10, static, dummy video -> third_party/sdl2",
    ),
    (
        "fetch-mips-tools",
        fetch::mips_tools,
        "Zig and qemu-user-static -> third_party/mips-tools",
    ),
    (
        "build-upstream-test-deps",
        deps::upstream_test_deps,
        "build the libraries the upstream tests link [jobs]",
    ),
    (
        "build-wasm-demo",
        deps::wasm_demo,
        "build crates/webp-wasm and copy the .wasm next to the demo page",
    ),
    (
        "gen-libtiff-tables",
        gen_tiff::run_cmd,
        "regenerate crates/rs-libtiff/src/{consts,fieldtab,fax3sm}.rs",
    ),
    (
        "gen-font-9x15",
        gen_font::run_cmd,
        "regenerate crates/webp-viewer/src/font_data.rs",
    ),
];

fn usage() {
    eprintln!("usage: cargo xtask <command> [args]\n\ncommands:");
    let mut all: Vec<(&str, &str)> = COMMANDS.iter().map(|(n, _, d)| (*n, *d)).collect();
    all.push((
        "run-upstream-tests",
        "upstream libwebp test suite vs the C library and the port (--help for flags)",
    ));
    all.push((
        "check-wic-bindings",
        "check the WIC bindings against wincodec.h <include dir> [compiler...]",
    ));
    all.sort();
    for (n, d) in all {
        eprintln!("  {n:<26} {d}");
    }
}

fn fail(code: i32, msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::from(code as u8)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        usage();
        return ExitCode::from(2);
    };
    match cmd.as_str() {
        "-h" | "--help" | "help" => {
            usage();
            return ExitCode::SUCCESS;
        }
        "run-upstream-tests" => {
            return match upstream::entry(rest) {
                Ok(()) => ExitCode::SUCCESS,
                Err((code, msg)) => fail(code, &msg),
            }
        }
        "check-wic-bindings" => {
            return match wic::run_cmd(rest) {
                Ok(0) => ExitCode::SUCCESS,
                Ok(code) => ExitCode::from(code as u8),
                Err(msg) => fail(1, &msg),
            }
        }
        _ => {}
    }
    match COMMANDS.iter().find(|(n, _, _)| n == cmd) {
        Some((_, f, _)) => match f(rest) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => fail(1, &msg),
        },
        None => {
            usage();
            fail(2, &format!("unknown command: {cmd}"))
        }
    }
}
