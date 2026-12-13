// Port of the command-line programs in examples/ (see each module for its C source file).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Rust ports of the libwebp command-line tools. Every tool is a function
//! `fn(&mut Ctx, &[String]) -> i32` over an in-memory [`Ctx`] (stdin bytes, captured stdout/stderr), so tests can
//! call [`run`] and compare against the original binaries. Files named on the command line are read and written on
//! the real file system.
#![forbid(unsafe_code)]

pub mod cwebp;
pub mod dwebp;
pub mod util;
pub mod webpinfo;
pub mod webpmux;

/// I/O environment of one tool invocation.
#[derive(Default)]
pub struct Ctx {
    pub stdin: Vec<u8>,
    pub stdin_used: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Ctx {
    pub fn new(stdin: &[u8]) -> Self {
        Ctx { stdin: stdin.to_vec(), ..Default::default() }
    }
}

/// Result of [`run`].
#[derive(Debug, Clone)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// `printf` into the captured stdout.
#[macro_export]
macro_rules! out {
    ($c:expr, $($a:tt)*) => {{ use std::io::Write as _; let _ = write!($c.stdout, $($a)*); }};
}
/// `fprintf(stderr, ...)` into the captured stderr.
#[macro_export]
macro_rules! err {
    ($c:expr, $($a:tt)*) => {{ use std::io::Write as _; let _ = write!($c.stderr, $($a)*); }};
}

/// Runs the tool `name` (e.g. "cwebp") with `args` (without argv[0]) and the given stdin.
pub fn run(name: &str, args: &[String], stdin: &[u8]) -> Output {
    let mut ctx = Ctx::new(stdin);
    let code = match name {
        "cwebp" => cwebp::main(&mut ctx, args),
        "dwebp" => dwebp::main(&mut ctx, args),
        "webpinfo" => webpinfo::main(&mut ctx, args),
        "webpmux" => webpmux::main(&mut ctx, args),
        _ => {
            err!(ctx, "unknown tool {}\n", name);
            1
        }
    };
    Output { code, stdout: ctx.stdout, stderr: ctx.stderr }
}

/// Entry point shared by the binaries.
pub fn bin_main(name: &str) -> ! {
    use std::io::{Read, Write};
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ctx = Ctx::default();
    // stdin is only read when a tool asks for it; read lazily by pre-reading only if not a terminal is not
    // possible portably, so the tools call `util::read_stdin` which consults `ctx.stdin`; here we pre-load it
    // when the command line names "-" or is argument-less.
    if args.iter().any(|a| a == "-") {
        let _ = std::io::stdin().read_to_end(&mut ctx.stdin);
    }
    let code = match name {
        "cwebp" => cwebp::main(&mut ctx, &args),
        "dwebp" => dwebp::main(&mut ctx, &args),
        "webpinfo" => webpinfo::main(&mut ctx, &args),
        "webpmux" => webpmux::main(&mut ctx, &args),
        _ => 1,
    };
    let _ = std::io::stdout().write_all(&ctx.stdout);
    let _ = std::io::stderr().write_all(&ctx.stderr);
    std::process::exit(code);
}
